//! Signing in to the portal through the identity provider for requesters (docs/domain-rules.md,
//! "Portal"; ADR 0017): the browser is sent there from the portal's sign-in page, and comes back
//! to the callback, which opens the requester's portal session or sends it back to that page.
//! Every refusal reaches the browser as the same answer; the log says which rule refused.

use axum::{
    Json,
    extract::{Query, State},
    http::HeaderMap,
    response::Redirect,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::client_address::ClientAddress;
use super::identity_provider::{come_back, set_out, sign_in_error};
use super::{ApiError, AppState, IdentityProviderButton};
use crate::oidc::{CallbackQuery, Provider, REQUESTERS};
use crate::portal::{self, API_PATH, Language, SESSION_COOKIE};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(sign_in_options))
        .routes(routes!(begin))
        .routes(routes!(callback))
}

/// The cookie that keeps the language of the portal's page a sign-in set out from, until the
/// browser comes back: a requester without a portal language yet takes it, as with a link.
const LANGUAGE_COOKIE: &str = "hd_portal_sign_in_language";

/// What every refusal sends the browser back to the sign-in page with, whichever rule refused, so
/// that signing in tells nobody who is registered.
const REFUSED: &str = "refused";

/// How requesters can sign in to the portal, for its sign-in page.
#[derive(Serialize, ToSchema)]
struct PortalSignInOptions {
    /// Whether they can ask for a link sent by e-mail: always, unless the installation switched it
    /// off and an identity provider for requesters is configured.
    email_link: bool,
    /// The identity provider for requesters' button, when one is configured.
    identity_provider: Option<IdentityProviderButton>,
}

/// How requesters can sign in to the portal; asked before anyone is signed in.
#[utoipa::path(get, path = "/api/portal/session/options", tag = "portal",
    responses((status = OK, body = PortalSignInOptions)))]
async fn sign_in_options(
    State(state): State<AppState>,
) -> Result<Json<PortalSignInOptions>, ApiError> {
    Ok(Json(PortalSignInOptions {
        email_link: super::portal::email_link_on(&state).await?,
        identity_provider: state.portal_identity_provider.as_ref().map(|provider| {
            IdentityProviderButton {
                label: provider.label().to_owned(),
            }
        }),
    }))
}

/// The language of the portal's page a sign-in sets out from.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
struct SettingOut {
    /// The language a requester signing in for the first time takes, as with a link: the one the
    /// page speaks if the person chose it there, else their browser's. English when not given.
    language: Option<Language>,
}

/// The identity provider for requesters, configured or not found.
fn provider(state: &AppState) -> Result<&Provider, ApiError> {
    state
        .portal_identity_provider
        .as_deref()
        .ok_or(ApiError::NotFound("identity provider for requesters"))
}

/// Sends the browser to the identity provider for requesters to sign in to the portal; it comes
/// back to the callback. A browser that starts again replaces the sign-in it had under way.
#[utoipa::path(get, path = "/api/portal/identity-provider", tag = "portal", params(SettingOut),
    responses((status = SEE_OTHER, description = "To the identity provider, or back to the \
        portal's sign-in page with `sign_in_error=failed` when it cannot be reached"),
        (status = FORBIDDEN, body = super::Problem, description = "The browser marks the request \
        as something other than a navigation (`Sec-Fetch-Dest`, `Sec-Fetch-Mode`)"),
        (status = NOT_FOUND, body = super::Problem, description = "No identity provider for \
        requesters is configured"),
        (status = TOO_MANY_REQUESTS, body = super::Problem, description = "Too many sign-ins \
        to the portal under way from the client's address; `Retry-After` says when one ends")))]
async fn begin(
    State(state): State<AppState>,
    ClientAddress(address): ClientAddress,
    Query(setting_out): Query<SettingOut>,
    headers: HeaderMap,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), ApiError> {
    let provider = provider(&state)?;
    let (jar, redirect) = set_out(&state.db, provider, None, address, &headers, jar).await?;
    let language = setting_out.language.unwrap_or(Language::En);
    // Beside the state, under the same path, for as long.
    let cookie = Cookie::build((LANGUAGE_COOKIE, language_code(language)))
        .path(REQUESTERS.begin_path)
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .max_age(time::Duration::minutes(10));
    Ok((jar.add(cookie), redirect))
}

fn language_code(language: Language) -> &'static str {
    match language {
        Language::En => "en",
        Language::It => "it",
    }
}

/// Where the identity provider for requesters sends the browser back: opens the requester's
/// portal session, ending the one the browser had, and goes to the portal; or back to the portal's
/// sign-in page with `sign_in_error`: `refused` when the help desk does not let the person in,
/// whatever the reason, and `failed` when the sign-in itself did not work. The first sign-in
/// links the provider's identity by its verified address, to that address's requester or to one
/// made of the customer its domain is registered on; later ones find the requester by the
/// identity.
#[utoipa::path(get, path = "/api/portal/identity-provider/callback", tag = "portal",
    params(CallbackQuery),
    responses((status = SEE_OTHER, description = "To the portal, signed in, or to its sign-in \
        page with the reason"),
        (status = NOT_FOUND, body = super::Problem, description = "No identity provider for \
        requesters is configured")))]
async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> Result<(CookieJar, Redirect), ApiError> {
    let provider = provider(&state)?;
    let language = match jar.get(LANGUAGE_COOKIE).map(Cookie::value) {
        Some("it") => Language::It,
        _ => Language::En,
    };
    let jar = jar.remove(Cookie::build(LANGUAGE_COOKIE).path(REQUESTERS.begin_path));
    let (jar, identity) = match come_back(&state.db, provider, None, jar, &query).await {
        (jar, Ok(identity)) => (jar, identity),
        (jar, Err(failed)) => return Ok((jar, failed)),
    };
    let now = state.session_limits.now();
    match portal::sign_in_through_provider(&state.db, &identity, language, now).await? {
        Ok(token) => {
            // The browser's earlier session, whoever's it was, ends: its cookie is replaced.
            if let Some(earlier) = jar.get(SESSION_COOKIE) {
                portal::sign_out(&state.db, earlier.value(), &state.session_limits).await?;
            }
            tracing::info!(
                side = REQUESTERS.name,
                subject = %identity.subject,
                "signed in to the portal through the identity provider"
            );
            let cookie = super::session_cookie(SESSION_COOKIE, API_PATH, token);
            Ok((jar.add(cookie), Redirect::to(REQUESTERS.sign_in_page)))
        }
        Err(refusal) => {
            // The subject and the rule, never the address, which may be someone's.
            tracing::info!(
                side = REQUESTERS.name,
                subject = %identity.subject,
                reason = refusal.code(),
                "sign-in to the portal through the identity provider refused"
            );
            Ok((jar, sign_in_error(REQUESTERS, REFUSED)))
        }
    }
}
