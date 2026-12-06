//! The portal's API, for requesters, apart from the agents': under its own prefix, with its own
//! session cookie, which the browser sends to this prefix only (docs/domain-rules.md, "Portal";
//! ADR 0017). Every route but asking for a link and following it resolves the signed-in requester
//! first.

use axum::{
    Json,
    extract::{FromRequestParts, State},
    http::{StatusCode, request::Parts},
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{ApiError, AppState, Problem, REFRESH_HEADER, TimeLeft};
use crate::auth::Activity;
use crate::portal::{self, API_PATH, Language, SESSION_COOKIE, SignedInRequester};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(ask_sign_in_link))
        .routes(routes!(current_session, follow_sign_in_link, sign_out))
        .routes(routes!(time_left))
        .routes(routes!(choose_language))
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
        let jar = CookieJar::from_headers(&parts.headers);
        let Some(cookie) = jar.get(SESSION_COOKIE) else {
            return Err(ApiError::Unauthorized);
        };
        let activity = if parts.headers.contains_key(REFRESH_HEADER) {
            Activity::OwnRefresh
        } else {
            Activity::Person
        };
        portal::requester_for(&state.db, cookie.value(), &state.session_limits, activity)
            .await?
            .ok_or(ApiError::Unauthorized)
    }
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

/// Sends a link to sign in to the portal to the address, when it is one of a requester's, valid
/// once for 15 minutes. The answer is the same whether or not the address leads to anyone. Refused
/// (503) when the deployment does not say the help desk's public address or its own address, which
/// links need.
#[utoipa::path(post, path = "/api/portal/sign-in-link", tag = "portal",
    request_body = SignInLinkRequest,
    responses((status = ACCEPTED, description = "Sent, if the address leads to a requester"),
        (status = BAD_REQUEST, body = Problem),
        (status = SERVICE_UNAVAILABLE, body = Problem,
            description = "The help desk cannot send sign-in links: `code` is \
                `sign_in_links_unavailable`")))]
async fn ask_sign_in_link(
    State(state): State<AppState>,
    Json(request): Json<SignInLinkRequest>,
) -> Result<StatusCode, ApiError> {
    let address = crate::requesters::clean_address(&request.address)
        .map_err(|why| ApiError::BadRequest(why.to_string()))?;
    let Some(links) = &state.portal_links else {
        return Err(ApiError::SignInLinksUnavailable);
    };
    portal::send_link(
        &state.db,
        links,
        &address,
        request.language,
        state.session_limits.now(),
    )
    .await?;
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
    /// The address they signed in with.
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

/// Follows a sign-in link: signs the requester in and sets the portal's session cookie. A link
/// works once, and not after it ends; one that does not work any more is refused (401), the same
/// for every reason.
#[utoipa::path(post, path = "/api/portal/session", tag = "portal", request_body = FollowedLink,
    responses((status = OK, body = PortalSession), (status = UNAUTHORIZED, body = Problem)))]
async fn follow_sign_in_link(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(link): Json<FollowedLink>,
) -> Result<(CookieJar, Json<PortalSession>), ApiError> {
    let token = portal::follow_link(
        &state.db,
        &link.token,
        link.language,
        state.session_limits.now(),
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;
    // Not counted as activity again: the session has just opened.
    let requester = portal::requester_for(
        &state.db,
        &token,
        &state.session_limits,
        Activity::OwnRefresh,
    )
    .await?
    .ok_or(ApiError::Unauthorized)?;
    Ok((jar.add(session_cookie(token)), Json(requester.into())))
}

/// The cookie that carries a requester's session token, sent only to the portal's API. It has no
/// expiry, so that the browser forgets it when it closes; how long the session lasts is the
/// core's to say (ADR 0013).
fn session_cookie(token: String) -> Cookie<'static> {
    Cookie::build((SESSION_COOKIE, token))
        .path(API_PATH)
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .build()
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

/// Signs the requester out of the portal.
#[utoipa::path(delete, path = "/api/portal/session", tag = "portal",
    responses((status = NO_CONTENT)))]
async fn sign_out(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, StatusCode), ApiError> {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        portal::sign_out(&state.db, cookie.value()).await?;
    }
    Ok((
        jar.remove(Cookie::build(SESSION_COOKIE).path(API_PATH)),
        StatusCode::NO_CONTENT,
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
