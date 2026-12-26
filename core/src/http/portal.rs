//! The portal's API, for requesters, apart from the agents': under its own prefix, with its own
//! session cookie, which the browser sends to this prefix only (docs/domain-rules.md, "Portal";
//! ADR 0017). Every route but asking for a link and following it resolves the signed-in requester
//! first.

use axum::{
    Json,
    extract::{FromRequestParts, Path, Query, State},
    http::{StatusCode, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::client_address::ClientAddress;
use super::identity_provider::end_provider_session;
use super::{ApiError, AppState, Problem, SignedOut, TimeLeft};
use crate::auth::Activity;
use crate::portal::{self, API_PATH, Language, SESSION_COOKIE, SignedInRequester};
use crate::portal_tickets::{
    self, NewPortalMessage, NewPortalTicket, PortalAsset, PortalTicketDetail, PortalTicketList,
};
use crate::topics::OfferedTopic;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(ask_sign_in_link))
        .routes(routes!(current_session, follow_sign_in_link, sign_out))
        .routes(routes!(time_left))
        .routes(routes!(choose_language))
        .routes(routes!(list_tickets, open_ticket))
        .routes(routes!(get_ticket))
        .routes(routes!(write_message))
        .routes(routes!(offered_topics))
        .routes(routes!(held_assets))
}

/// Requires a requester signed in to the portal, in a live session; an agent's session opens
/// nothing here. Unless the request carries the header `hd-refresh`, it is the requester's
/// activity, and starts the time without activity again.
impl FromRequestParts<AppState> for SignedInRequester {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let (token, activity) = super::session_token(parts, SESSION_COOKIE)?;
        portal::requester_for(&state.db, &token, &state.session_limits, activity)
            .await?
            .ok_or(ApiError::Unauthorized)
    }
}

/// Whether requesters can sign in with an e-mail link now: switched on, or no identity provider for
/// requesters configured.
pub(super) async fn email_link_on(state: &AppState) -> Result<bool, ApiError> {
    let provider_configured = state.portal_identity_provider.is_some();
    Ok(crate::email_link::usable(&state.db, provider_configured).await?)
}

/// An address to send a sign-in link to.
#[derive(Deserialize, ToSchema)]
struct SignInLinkRequest {
    /// One of the requester's addresses.
    address: String,
    /// The language of the page that asks, which the e-mail is written in until the requester has
    /// chosen one for the portal.
    language: Language,
}

/// Sends a link to sign in to the portal to the address, valid once for 15 minutes, when it is one
/// of a requester's or its domain is registered on a customer; it voids the links sent before to
/// the address or to any of the requester's. Every request counts in the limits on failed
/// sign-ins, for the address and from the client's network address: past them it is slowed, then
/// refused without a link. Links to addresses of a registered domain that lead to no requester yet
/// are limited per domain as well, once the address is looked up. The answer is the same whether
/// or not the address leads to anyone, and whether or not the request was refused or held back
/// for its domain; it comes once the request is counted, before the address is looked up, so that
/// its time says nothing of the address either. Refused (403) while
/// the e-mail link is off, and (503) when the deployment does not say the help desk's public
/// address or its own address, which links need.
#[utoipa::path(post, path = "/api/portal/sign-in-link", tag = "portal",
    request_body = SignInLinkRequest,
    responses((status = ACCEPTED,
            description = "Sent, if the address leads to a requester or a registered domain and \
                the request is within the limits"),
        (status = BAD_REQUEST, body = Problem),
        (status = FORBIDDEN, body = Problem,
            description = "Signing in with an e-mail link is off: `code` is `sign_in_links_off`"),
        (status = SERVICE_UNAVAILABLE, body = Problem,
            description = "The help desk cannot send sign-in links: `code` is \
                `sign_in_links_unavailable`")))]
async fn ask_sign_in_link(
    State(state): State<AppState>,
    ClientAddress(client): ClientAddress,
    Json(request): Json<SignInLinkRequest>,
) -> Result<StatusCode, ApiError> {
    let address = crate::requesters::clean_address(&request.address)
        .map_err(|why| ApiError::BadRequest(why.to_string()))?;
    if !email_link_on(&state).await? {
        return Err(ApiError::SignInLinksOff);
    }
    let Some(links) = &state.portal_links else {
        return Err(ApiError::SignInLinksUnavailable);
    };
    // A refused request is answered as any other, at once; a slowed one answers late, which shows
    // whoever floods the page that they are held back, but nothing of the address.
    if !state
        .sign_in_limits
        .count_link_request(&state.db, &address, client)
        .await?
    {
        return Ok(StatusCode::ACCEPTED);
    }
    // Looking the address up and sending the link take longer for an address that leads
    // somewhere, and may wait for the outbox: they are done after the answer.
    let (db, links, now) = (state.db.clone(), links.clone(), state.session_limits.now());
    let limits = state.sign_in_limits.clone();
    let provider_configured = state.portal_identity_provider.is_some();
    state.after_answer.spawn(async move {
        let language = request.language;
        let sent = portal::send_link(
            &db,
            &links,
            &limits,
            &address,
            language,
            provider_configured,
            now,
        );
        if let Err(error) = sent.await {
            // Without the address, which may be someone's.
            tracing::error!(error = format!("{error}"), "sending a sign-in link failed");
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// The token of a sign-in link, as the portal's page found it in the link.
#[derive(Deserialize, ToSchema)]
struct FollowedLink {
    token: String,
    /// The language the portal speaks in the requester's browser, which becomes theirs at their
    /// first sign-in.
    language: Language,
}

/// The requester signed in to the portal.
#[derive(Serialize, ToSchema)]
struct PortalSession {
    /// Their name, when the help desk knows it.
    name: Option<String>,
    /// The address they signed in with, or another of theirs their session goes on with since that
    /// one was taken from them.
    address: String,
    /// Their customer's name.
    customer: String,
    /// The language the portal speaks to them.
    language: Language,
}

impl From<SignedInRequester> for PortalSession {
    fn from(requester: SignedInRequester) -> Self {
        PortalSession {
            name: requester.name,
            address: requester.address,
            customer: requester.customer,
            language: requester.language.unwrap_or(Language::En),
        }
    }
}

/// Follows a sign-in link: signs the requester in and sets the portal's session cookie, ending the
/// session the browser had, if any. A link works once, and not after it ends, nor while the e-mail
/// link is off; one that does not work is refused (401), the same for every reason.
#[utoipa::path(post, path = "/api/portal/session", tag = "portal", request_body = FollowedLink,
    responses((status = OK, body = PortalSession), (status = UNAUTHORIZED, body = Problem)))]
async fn follow_sign_in_link(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(link): Json<FollowedLink>,
) -> Result<(CookieJar, Json<PortalSession>), ApiError> {
    // Switching the e-mail link off voids the links sent before, also one being followed now; this
    // refuses one the core was still sending as it went off.
    if !email_link_on(&state).await? {
        return Err(ApiError::Unauthorized);
    }
    let token = portal::follow_link(
        &state.db,
        &link.token,
        link.language,
        state.session_limits.now(),
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;
    // The browser's earlier session, whoever's it was, ends: its cookie is replaced.
    if let Some(earlier) = jar.get(SESSION_COOKIE) {
        portal::sign_out(&state.db, earlier.value(), &state.session_limits).await?;
    }
    // Not counted as activity again: the session has just opened.
    let requester = portal::requester_for(
        &state.db,
        &token,
        &state.session_limits,
        Activity::OwnRefresh,
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;
    // Sent only to the portal's API.
    let cookie = super::session_cookie(SESSION_COOKIE, API_PATH, token);
    Ok((jar.add(cookie), Json(requester.into())))
}

/// The requester signed in to the portal.
#[utoipa::path(get, path = "/api/portal/session", tag = "portal",
    responses((status = OK, body = PortalSession), (status = UNAUTHORIZED, body = Problem)))]
async fn current_session(requester: SignedInRequester) -> Json<PortalSession> {
    Json(requester.into())
}

/// How long the requester's session has left, for the portal to warn before either limit. Asked
/// with the header `hd-refresh` it is no activity; asked without, it is, and keeps the requester
/// signed in.
#[utoipa::path(get, path = "/api/portal/session/time-left", tag = "portal",
    params(("hd-refresh" = Option<String>, Header,
        description = "Any value: a request the portal makes on its own, which is no activity")),
    responses((status = OK, body = TimeLeft), (status = UNAUTHORIZED, body = Problem)))]
async fn time_left(requester: SignedInRequester) -> Json<TimeLeft> {
    Json(TimeLeft {
        inactivity_seconds: requester.time_left.inactivity.whole_seconds(),
        maximum_seconds: requester.time_left.maximum.whole_seconds(),
    })
}

/// Signs the requester out of the portal, and says where the browser goes to sign out of the
/// identity provider for requesters too, for a session opened through it.
#[utoipa::path(delete, path = "/api/portal/session", tag = "portal",
    responses((status = OK, body = SignedOut)))]
async fn sign_out(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, Json<SignedOut>), ApiError> {
    let mut identity_provider_sign_out = None;
    if let Some(cookie) = jar.get(SESSION_COOKIE)
        && let Some(id_token) =
            portal::sign_out(&state.db, cookie.value(), &state.session_limits).await?
        && let Some(provider) = state.portal_identity_provider.as_deref()
    {
        identity_provider_sign_out = end_provider_session(provider, None, &id_token).await;
    }
    Ok((
        jar.remove(Cookie::build(SESSION_COOKIE).path(API_PATH)),
        Json(SignedOut {
            identity_provider_sign_out,
        }),
    ))
}

/// The language a requester chooses for the portal.
#[derive(Deserialize, ToSchema)]
struct LanguageChoice {
    language: Language,
}

/// Keeps the language the requester chose for the portal, which it then speaks to them wherever
/// they sign in, and writes their sign-in links in.
#[utoipa::path(put, path = "/api/portal/language", tag = "portal", request_body = LanguageChoice,
    responses((status = NO_CONTENT), (status = UNAUTHORIZED, body = Problem)))]
async fn choose_language(
    State(state): State<AppState>,
    requester: SignedInRequester,
    Json(choice): Json<LanguageChoice>,
) -> Result<StatusCode, ApiError> {
    portal::choose_language(&state.db, requester.id, choice.language).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Which of the requester's tickets to list.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct PortalTicketFilter {
    /// Comma-separated states, e.g. `open,waiting`; every state when empty.
    state: Option<String>,
}

/// The tickets the requester sees: those they are the requester of and, for a key requester, every
/// ticket of their customer, those without a requester included, the list then naming the customer
/// and each ticket saying whose it is; never a parent ticket; the last changed first (at most
/// 200).
#[utoipa::path(get, path = "/api/portal/tickets", tag = "portal", params(PortalTicketFilter),
    responses((status = OK, body = PortalTicketList), (status = BAD_REQUEST, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn list_tickets(
    requester: SignedInRequester,
    State(state): State<AppState>,
    Query(filter): Query<PortalTicketFilter>,
) -> Result<Json<PortalTicketList>, ApiError> {
    let states = super::tickets::states(filter.state.as_deref())?;
    Ok(Json(
        portal_tickets::list(&state.db, &requester, states.as_deref()).await?,
    ))
}

/// A ticket the requester sees, with its conversation: the messages the help desk received on it,
/// but those from another customer's people, and the replies it sent. Any other ticket is not
/// found, as one that does not exist.
#[utoipa::path(get, path = "/api/portal/tickets/{number}", tag = "portal",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = PortalTicketDetail), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_ticket(
    requester: SignedInRequester,
    State(state): State<AppState>,
    Path(number): Path<i64>,
) -> Result<Json<PortalTicketDetail>, ApiError> {
    Ok(Json(
        portal_tickets::detail(&state.db, &requester, number).await?,
    ))
}

/// The ticket the requester's message is on.
#[derive(Serialize, ToSchema)]
struct WrittenPortalMessage {
    /// The ticket's number: the one written on or, when it was closed, the new ticket the message
    /// opened.
    number: i64,
}

/// Writes the requester's message on a ticket they see, as a message received: it reopens a
/// waiting or resolved ticket, and on a closed one opens a new ticket of the requester's own,
/// with the closed ticket's title, which the answer gives and which follows the closed one for
/// agents. It changes no address replies go to.
/// Any other ticket is not found, as one that does not exist. A requester who departed, or whose
/// customer was offboarded, is signed out.
#[utoipa::path(post, path = "/api/portal/tickets/{number}/messages", tag = "portal",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = NewPortalMessage,
    responses((status = CREATED, body = WrittenPortalMessage), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn write_message(
    requester: SignedInRequester,
    State(state): State<AppState>,
    Path(number): Path<i64>,
    Json(new): Json<NewPortalMessage>,
) -> Result<(StatusCode, Json<WrittenPortalMessage>), ApiError> {
    let number = portal_tickets::write(&state.db, &state.clock, &requester, number, &new)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok((StatusCode::CREATED, Json(WrittenPortalMessage { number })))
}

/// The ticket the requester opened.
#[derive(Serialize, ToSchema)]
struct OpenedPortalTicket {
    number: i64,
}

/// Opens a ticket of the requester's own, for their customer, with normal priority, a topic the
/// portal offers and, optionally, an active asset they hold; its first message is the one they
/// wrote. It skips the inbox, and no e-mail confirms it. Agents' replies go to the address the
/// requester signed in with, until they write on the ticket by e-mail. A topic or an asset the
/// portal does not offer is not found, as one that does not exist. A requester who departed, or
/// whose customer was offboarded, is signed out.
#[utoipa::path(post, path = "/api/portal/tickets", tag = "portal", request_body = NewPortalTicket,
    responses((status = CREATED, body = OpenedPortalTicket), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn open_ticket(
    requester: SignedInRequester,
    State(state): State<AppState>,
    Json(new): Json<NewPortalTicket>,
) -> Result<(StatusCode, Json<OpenedPortalTicket>), ApiError> {
    let number = portal_tickets::open(&state.db, &state.clock, &requester, &new)
        .await?
        .ok_or(ApiError::Unauthorized)?;
    Ok((StatusCode::CREATED, Json(OpenedPortalTicket { number })))
}

/// The topics the requester may choose for a ticket they open, as a tree, each level by English
/// name: those seen by requesters, under topics seen by requesters, and not retired.
#[utoipa::path(get, path = "/api/portal/topics", tag = "portal",
    responses((status = OK, body = Vec<OfferedTopic>), (status = UNAUTHORIZED, body = Problem)))]
async fn offered_topics(
    _requester: SignedInRequester,
    State(state): State<AppState>,
) -> Result<Json<Vec<OfferedTopic>>, ApiError> {
    Ok(Json(crate::topics::offered_to_requesters(&state.db).await?))
}

/// The active assets the requester holds, by kind then name: those a ticket they open may be
/// about.
#[utoipa::path(get, path = "/api/portal/assets", tag = "portal",
    responses((status = OK, body = Vec<PortalAsset>), (status = UNAUTHORIZED, body = Problem)))]
async fn held_assets(
    requester: SignedInRequester,
    State(state): State<AppState>,
) -> Result<Json<Vec<PortalAsset>>, ApiError> {
    Ok(Json(
        portal_tickets::held_assets(&state.db, &requester).await?,
    ))
}
