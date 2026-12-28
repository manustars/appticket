//! Signing in through the agents' OpenID Connect identity provider: the browser is sent there,
//! and comes back to the callback, which opens the product's session or says on the sign-in page
//! why not. The steps that do not depend on whom the provider signs in take the provider, so that
//! each of the core's providers goes through them.

use std::net::IpAddr;
use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::Redirect,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use sqlx::PgPool;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::client_address::ClientAddress;
use super::{ApiError, AppState};
use crate::identities::{self, Identity, Refusal};
use crate::mail_status::Tracker;
use crate::oidc::{AGENTS, Begin, BrowserError, CallbackQuery, Config, Provider, Side};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(begin))
        .routes(routes!(callback))
}

/// The configured identity provider, and the record of what signing in through it last did, for
/// the agents who view its state: the issuer, and errors without the client's secret.
pub fn connect(config: Config) -> anyhow::Result<(Arc<Provider>, Tracker)> {
    let activity = Tracker::new(
        config.issuer.as_str().to_owned(),
        vec![config.client_secret.secret().clone()],
    );
    Ok((Provider::new(config)?, activity))
}

/// Records a failure of signing in through the identity provider: one in reaching it or in what
/// it answered, not in what a browser brought back, which anyone can make up, nor in the help
/// desk's own database.
fn record_failure(activity: Option<&Tracker>, error: &anyhow::Error) {
    if let Some(activity) = activity
        && !error.is::<BrowserError>()
        && !error.is::<sqlx::Error>()
    {
        activity.failed(error);
    }
}

/// The side's sign-in page after a sign-in that did not open a session, saying why.
pub(super) fn sign_in_error(side: Side, reason: &str) -> Redirect {
    Redirect::to(&format!("{}?sign_in_error={reason}", side.sign_in_page))
}

/// Whether the browser says that the request is anything but a person's navigation, such as a
/// page loading an image, a script or a frame, or fetching: `Sec-Fetch-Dest` other than
/// `document` or `Sec-Fetch-Mode` other than `navigate`, which a page cannot write. A client that
/// does not send them says nothing.
fn marked_as_no_navigation(headers: &HeaderMap) -> bool {
    [
        ("sec-fetch-dest", "document"),
        ("sec-fetch-mode", "navigate"),
    ]
    .into_iter()
    .any(|(name, navigation)| {
        headers
            .get_all(name)
            .iter()
            .any(|value| value.as_bytes() != navigation.as_bytes())
    })
}

/// Sets a sign-in out at `provider` from `address`, for a request with `headers`: the browser
/// goes there, keeping the sign-in's state in the side's cookie, in place of the one it had under
/// way; or back to the side's sign-in page with `failed` when the provider cannot be reached.
/// Only a navigation sets one out: anything else is refused before it takes a place among the
/// address's sign-ins under way or the provider is asked.
pub(super) async fn set_out(
    db: &PgPool,
    provider: &Provider,
    activity: Option<&Tracker>,
    address: IpAddr,
    headers: &HeaderMap,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), ApiError> {
    if marked_as_no_navigation(headers) {
        return Err(ApiError::Forbidden(
            "signing in through the identity provider starts only by opening its page in the \
             browser"
                .into(),
        ));
    }
    let side = provider.side();
    let replaced = jar.get(side.state_cookie).map(Cookie::value);
    match provider.begin(db, address, replaced).await {
        Ok(Begin::TooMany { retry_after }) => {
            tracing::warn!(side = side.name, %address, "too many sign-ins through the identity provider under way");
            Err(ApiError::TooManySignInsUnderWay { retry_after })
        }
        Ok(Begin::Redirect(redirect)) => {
            let cookie = Cookie::build((side.state_cookie, redirect.state))
                .path(side.begin_path)
                .http_only(true)
                .secure(true)
                // Lax: sent along when the provider sends the browser back.
                .same_site(SameSite::Lax)
                .max_age(time::Duration::minutes(10));
            Ok((jar.add(cookie), Redirect::to(redirect.url.as_str())))
        }
        Err(error) => {
            tracing::warn!(
                side = side.name,
                error = format!("{error:#}"),
                "the identity provider cannot be reached"
            );
            record_failure(activity, &error);
            Ok((jar, sign_in_error(side, "failed")))
        }
    }
}

/// Checks the browser's return from `provider`, removing the sign-in's state cookie: who signed
/// in, or the side's sign-in page with `failed`.
pub(super) async fn come_back(
    db: &PgPool,
    provider: &Provider,
    activity: Option<&Tracker>,
    jar: CookieJar,
    query: &CallbackQuery,
) -> (CookieJar, Result<Identity, Redirect>) {
    let side = provider.side();
    let state_cookie = jar.get(side.state_cookie).map(|c| c.value().to_owned());
    let jar = jar.remove(Cookie::build(side.state_cookie).path(side.begin_path));
    match provider.finish(db, state_cookie.as_deref(), query).await {
        Ok(identity) => {
            // The provider said who signed in: it works, whatever the product makes of that.
            if let Some(activity) = activity {
                activity.succeeded();
            }
            (jar, Ok(identity))
        }
        Err(error) => {
            tracing::warn!(
                side = side.name,
                error = format!("{error:#}"),
                "signing in through the identity provider failed"
            );
            record_failure(activity, &error);
            (jar, Err(sign_in_error(side, "failed")))
        }
    }
}

/// Where to send the browser for `provider` to end the session it opened, if it offers it. A
/// provider that cannot be reached leaves the person signed out of the help desk only, and shows
/// as failing.
pub(super) async fn end_provider_session(
    provider: &Provider,
    activity: Option<&Tracker>,
    id_token: &crate::auth::IdToken,
) -> Option<String> {
    match provider.sign_out(id_token).await {
        Ok(url) => url.map(String::from),
        Err(error) => {
            tracing::warn!(
                side = provider.side().name,
                error = format!("{error:#}"),
                "the identity provider cannot be reached to end its session"
            );
            record_failure(activity, &error);
            None
        }
    }
}

/// Sends the browser to the identity provider to sign in; it comes back to the callback. A browser
/// that starts again replaces the sign-in it had under way.
#[utoipa::path(get, path = "/api/session/identity-provider", tag = "session",
    responses((status = SEE_OTHER, description = "To the identity provider, or back to the \
        sign-in page with `sign_in_error=failed` when it cannot be reached"),
        (status = FORBIDDEN, body = super::Problem, description = "The browser marks the request \
        as something other than a navigation (`Sec-Fetch-Dest`, `Sec-Fetch-Mode`)"),
        (status = NOT_FOUND, body = super::Problem, description = "No identity provider is \
        configured"),
        (status = TOO_MANY_REQUESTS, body = super::Problem, description = "Too many sign-ins \
        under way from the client's address; `Retry-After` says when one ends")))]
async fn begin(
    State(state): State<AppState>,
    ClientAddress(address): ClientAddress,
    headers: HeaderMap,
    jar: CookieJar,
) -> Result<(CookieJar, Redirect), ApiError> {
    let provider = state
        .identity_provider
        .as_ref()
        .ok_or(ApiError::NotFound("identity provider"))?;
    let activity = state.identity_provider_activity.as_ref();
    set_out(&state.db, provider, activity, address, &headers, jar).await
}

/// Where the identity provider sends the browser back: opens the product's session and goes to
/// the help desk, or back to the sign-in page with `sign_in_error` saying why not:
/// `not_in_authorized_group`, `no_email`, `email_of_another_agent`, `email_not_verified`,
/// `not_an_agent`, `deactivated` or `failed`. Someone in the authorized group who is not an agent
/// yet becomes one.
#[utoipa::path(get, path = "/api/session/identity-provider/callback", tag = "session",
    params(CallbackQuery),
    responses((status = SEE_OTHER, description = "To the help desk, signed in, or to the \
        sign-in page with the reason"),
        (status = NOT_FOUND, body = super::Problem, description = "No identity provider is \
        configured")))]
async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> Result<(CookieJar, Redirect), ApiError> {
    let provider = state
        .identity_provider
        .as_ref()
        .ok_or(ApiError::NotFound("identity provider"))?;
    let activity = state.identity_provider_activity.as_ref();
    let (jar, identity) = match come_back(&state.db, provider, activity, jar, &query).await {
        (jar, Ok(identity)) => (jar, identity),
        (jar, Err(failed)) => return Ok((jar, failed)),
    };
    let now = state.session_limits.now();
    match identities::sign_in(&state.db, &identity, now).await? {
        Ok(signed_in) => {
            tracing::info!(side = AGENTS.name, agent = %signed_in.agent, "signed in through the identity provider");
            let cookie = super::session_cookie(crate::auth::SESSION_COOKIE, "/", signed_in.token);
            Ok((jar.add(cookie), Redirect::to("/")))
        }
        Err(refusal) => {
            tracing::info!(side = AGENTS.name, subject = %identity.subject, reason = refusal.code(), "sign-in through the identity provider refused");
            Ok((jar, sign_in_error(provider.side(), refusal.code())))
        }
    }
}

/// Where to send the browser for the agents' identity provider to end the session it opened, if
/// the provider offers it.
pub(super) async fn sign_out(state: &AppState, id_token: &crate::auth::IdToken) -> Option<String> {
    let provider = state.identity_provider.as_ref()?;
    let activity = state.identity_provider_activity.as_ref();
    end_provider_session(provider, activity, id_token).await
}

impl Refusal {
    /// The reason the sign-in page is sent, which it shows in the agent's language.
    pub fn code(self) -> &'static str {
        match self {
            Refusal::NotInAuthorizedGroup => "not_in_authorized_group",
            Refusal::NoEmail => "no_email",
            Refusal::EmailOfAnotherAgent => "email_of_another_agent",
            Refusal::EmailNotVerified => "email_not_verified",
            Refusal::NotAnAgent => "not_an_agent",
            Refusal::Deactivated => "deactivated",
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    //! Mostly against the development Keycloak (`dev/keycloak`, started by compose.yaml and in
    //! CI).

    use std::net::SocketAddr;

    use axum::body::Body;
    use axum::extract::ConnectInfo;
    use axum::http::{Request, StatusCode, header};
    use sqlx::PgPool;
    use tower::ServiceExt;
    use uuid::Uuid;

    use crate::http::tests::session_limits::{assert_ends_with_the_browser, session_set_cookie};
    use crate::http::{AppState, router};
    use crate::roles::Grant;

    use crate::oidc::keycloak::ISSUER;

    /// Lena's stable identifier at Keycloak.
    const LENA: &str = "6f1c2a0e-8d3b-4c55-9a41-0b7e2d6f3a01";
    /// Otto's stable identifier at Keycloak, where his address is not verified.
    const OTTO: &str = "6f1c2a0e-8d3b-4c55-9a41-0b7e2d6f3a02";

    /// Lena, Otto and Piet are in this group at Keycloak; Nadia is not.
    const GROUP: &str = "helpdesk-agents";

    fn state(db: &PgPool) -> AppState {
        state_with_issuer(db, ISSUER)
    }

    pub(in crate::http) fn state_with_issuer(db: &PgPool, issuer: &str) -> AppState {
        state_with(db, issuer, None, "groups")
    }

    /// The core, with `group` as the authorized group, looked for in the claim `claim`.
    fn state_with_group(db: &PgPool, group: &str, claim: &str) -> AppState {
        state_with(db, ISSUER, Some(group), claim)
    }

    fn state_with(
        db: &PgPool,
        issuer: &str,
        authorized_group: Option<&str>,
        group_claim: &str,
    ) -> AppState {
        let settings = crate::oidc::Settings {
            label: Some("Northgate".to_owned()),
            authorized_group: authorized_group.map(str::to_owned),
            group_claim: group_claim.to_owned(),
            ..crate::oidc::keycloak::settings(issuer, "hd-core", crate::oidc::keycloak::SECRET)
        };
        state_from(db, settings)
    }

    fn state_from(db: &PgPool, settings: crate::oidc::Settings) -> AppState {
        let config = crate::oidc::Config::from_settings(settings, Some("http://127.0.0.1:8080"))
            .unwrap()
            .unwrap();
        let (provider, activity) = super::connect(config).unwrap();
        AppState {
            identity_provider: Some(provider),
            identity_provider_activity: Some(activity),
            ..AppState::for_tests(db)
        }
    }

    /// What the core answered: status, Location and the cookies it set, as name=value, with the
    /// whole line that set the session cookie.
    struct Answer {
        status: StatusCode,
        location: String,
        cookies: Vec<String>,
        session_set_cookie: Option<String>,
        retry_after: Option<String>,
    }

    impl Answer {
        fn cookie(&self, name: &str) -> Option<String> {
            self.cookies
                .iter()
                .find(|c| c.starts_with(&format!("{name}=")))
                .filter(|c| c.len() > name.len() + 1)
                .cloned()
        }
    }

    /// The agent the session `token` belongs to while it is live, by the core's own clock.
    async fn signed_in_agent(state: &AppState, token: &str) -> Option<crate::auth::SignedIn> {
        crate::auth::agent_for(
            &state.db,
            token,
            &state.session_limits,
            crate::auth::Activity::OwnRefresh,
        )
        .await
        .unwrap()
    }

    /// Signs out of the help desk with the session `cookie`: the status and the body.
    async fn sign_out(state: &AppState, cookie: &str) -> (StatusCode, serde_json::Value) {
        let response = router(state.clone())
            .oneshot(
                Request::builder()
                    .method("DELETE")
                    .uri("/api/session")
                    .header(header::COOKIE, cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    async fn get(state: &AppState, uri: &str, cookie: Option<&str>) -> Answer {
        get_from(state, uri, cookie, "192.0.2.1").await
    }

    /// Asks the core for `uri` on a connection from the address `from`.
    async fn get_from(state: &AppState, uri: &str, cookie: Option<&str>, from: &str) -> Answer {
        let connection = ConnectInfo(SocketAddr::new(from.parse().unwrap(), 50000));
        let mut request = Request::builder().uri(uri).extension(connection);
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let response = router(state.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let set_cookies: Vec<String> = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_owned())
            .collect();
        Answer {
            session_set_cookie: session_set_cookie(response.headers()),
            retry_after: response
                .headers()
                .get(header::RETRY_AFTER)
                .map(|v| v.to_str().unwrap().to_owned()),
            status: response.status(),
            location: response
                .headers()
                .get(header::LOCATION)
                .map(|v| v.to_str().unwrap().to_owned())
                .unwrap_or_default(),
            cookies: set_cookies
                .iter()
                .map(|c| c.split(';').next().unwrap().to_owned())
                .collect(),
        }
    }

    /// A browser at Keycloak, which keeps its own cookies and follows no redirect.
    pub(in crate::http) fn browser() -> reqwest::Client {
        let tls = tokio_rustls::rustls::ClientConfig::builder_with_provider(std::sync::Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(tokio_rustls::rustls::RootCertStore::empty())
        .with_no_client_auth();
        reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    /// Opens the provider's page in `browser`, signs in there when it asks, and returns where
    /// the provider sends the browser back to; Keycloak warmed up first.
    pub(in crate::http) async fn at_keycloak(
        browser: &reqwest::Client,
        url: &str,
        user: &str,
    ) -> String {
        warm_up_keycloak().await;
        log_in_at_keycloak(browser, url, user).await
    }

    /// Signs Lena in at Keycloak alone, code exchanged for tokens, once per test process before
    /// any test signs in there. When the first sign-ins at the development Keycloak (26.8.2 in
    /// development mode) come at once, as the tests' do, about one start in a hundred leaves ID
    /// tokens without the claim `groups`, mostly everyone's until its realm cache is cleared;
    /// after one sign-in alone it did not happen in 400 fresh starts.
    async fn warm_up_keycloak() {
        static WARMED_UP: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
        WARMED_UP
            .get_or_init(|| async {
                let (challenge, verifier) = openidconnect::PkceCodeChallenge::new_random_sha256();
                let redirect = format!("http://127.0.0.1:8080{}", crate::oidc::CALLBACK_PATH);
                let mut url =
                    url::Url::parse(&format!("{ISSUER}/protocol/openid-connect/auth")).unwrap();
                url.query_pairs_mut()
                    .append_pair("client_id", "hd-core")
                    .append_pair("response_type", "code")
                    .append_pair("scope", "openid")
                    .append_pair("redirect_uri", &redirect)
                    .append_pair("state", "warm-up")
                    .append_pair("nonce", "warm-up")
                    .append_pair("code_challenge", challenge.as_str())
                    .append_pair("code_challenge_method", "S256");
                let back = log_in_at_keycloak(&browser(), url.as_str(), "lena").await;
                let code = url::Url::parse(&back)
                    .unwrap()
                    .query_pairs()
                    .find(|(name, _)| name == "code")
                    .expect("a code")
                    .1
                    .into_owned();
                let tokens = browser()
                    .post(format!("{ISSUER}/protocol/openid-connect/token"))
                    .basic_auth("hd-core", Some(crate::oidc::keycloak::SECRET))
                    .form(&[
                        ("grant_type", "authorization_code"),
                        ("code", &code),
                        ("redirect_uri", &redirect),
                        ("code_verifier", verifier.secret()),
                    ])
                    .send()
                    .await
                    .unwrap();
                assert!(
                    tokens.status().is_success(),
                    "{}",
                    tokens.text().await.unwrap()
                );
            })
            .await;
    }

    /// Opens the provider's page in `browser`, signs in there when it asks, and returns where
    /// the provider sends the browser back to.
    pub(in crate::http) async fn log_in_at_keycloak(
        browser: &reqwest::Client,
        url: &str,
        user: &str,
    ) -> String {
        let page = browser.get(url).send().await.unwrap();
        if page.status().is_redirection() {
            // Still signed in at the provider: straight back.
            return page.headers()[header::LOCATION]
                .to_str()
                .unwrap()
                .to_owned();
        }
        let html = page.text().await.unwrap();
        let form = &html[html.find("id=\"kc-form-login\"").expect("the login form")..];
        let action = &form[form.find("action=\"").unwrap() + 8..];
        let action = action[..action.find('"').unwrap()].replace("&amp;", "&");
        let password = format!("{user}-dev-password");
        let answer = browser
            .post(action)
            .form(&[
                ("username", user),
                ("password", &password),
                ("credentialId", ""),
            ])
            .send()
            .await
            .unwrap();
        assert!(
            answer.status().is_redirection(),
            "{}",
            answer.text().await.unwrap()
        );
        answer.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned()
    }

    /// The callback's path and query, as the browser would ask the core for it.
    fn path_of(url: &str) -> String {
        let url = url::Url::parse(url).unwrap();
        assert_eq!(url.path(), crate::oidc::CALLBACK_PATH);
        format!("{}?{}", url.path(), url.query().unwrap_or_default())
    }

    /// Sets out from the core, signs in at Keycloak as `user` and comes back: the core's answer.
    async fn sign_in_as(state: &AppState, user: &str) -> Answer {
        let begun = get(state, "/api/session/identity-provider", None).await;
        assert_eq!(begun.status, StatusCode::SEE_OTHER);
        let cookie = begun.cookie("hd_sign_in_state").expect("the state cookie");
        let back = at_keycloak(&browser(), &begun.location, user).await;
        get(state, &path_of(&back), Some(&cookie)).await
    }

    /// Shows the core's log in the output of a test that fails, such as what the ID token's group
    /// claim held when the core refused a sign-in, until the guard is dropped.
    fn show_the_log() -> tracing::subscriber::DefaultGuard {
        use tracing_subscriber::util::SubscriberInitExt;
        tracing_subscriber::fmt()
            .with_test_writer()
            .with_ansi(false)
            .with_max_level(tracing::Level::INFO)
            .set_default()
    }

    async fn agent(db: &PgPool, email: &str, name: &str) -> Uuid {
        crate::agents::add(db, &Grant::command_line(), email, name, None, None)
            .await
            .unwrap()
            .id
    }

    /// Lena signs in through Keycloak, in a session that ends with the browser, and signing out of
    /// the help desk sends the browser to Keycloak to end her session there too, and back to the
    /// sign-in page: the next sign-in asks for her password again.
    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn an_existing_agent_signs_in_through_keycloak_and_out_of_both(db: PgPool) {
        let state = state(&db);
        agent(&db, "ada@helpdesk.test", "Ada").await;
        let lena = agent(&db, "lena.marsh@example.com", "Lena").await;

        let begun = get(&state, "/api/session/identity-provider", None).await;
        assert_eq!(begun.status, StatusCode::SEE_OTHER);
        let to = url::Url::parse(&begun.location).unwrap();
        assert!(
            to.as_str()
                .starts_with(&format!("{ISSUER}/protocol/openid-connect/auth"))
        );
        let query: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
        assert_eq!(query["response_type"], "code");
        assert_eq!(query["code_challenge_method"], "S256");
        assert!(query["code_challenge"].len() >= 43);
        assert!(!query["nonce"].is_empty());
        assert!(query["scope"].split(' ').any(|s| s == "openid"));
        let cookie = begun.cookie("hd_sign_in_state").unwrap();
        assert_eq!(cookie, format!("hd_sign_in_state={}", query["state"]));
        let from: String = sqlx::query_scalar("SELECT address FROM identity_provider_sign_ins")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(from, "192.0.2.1");

        let keycloak = browser();
        let back = at_keycloak(&keycloak, &begun.location, "lena").await;
        let signed_in = get(&state, &path_of(&back), Some(&cookie)).await;
        assert_eq!(signed_in.status, StatusCode::SEE_OTHER);
        assert_eq!(signed_in.location, "/");
        let session = signed_in.cookie("hd_session").expect("a session");
        assert_ends_with_the_browser(&signed_in.session_set_cookie.unwrap());
        let token = session.trim_start_matches("hd_session=");
        let agent = signed_in_agent(&state, token).await.unwrap();
        assert_eq!(agent.id, lena);
        assert_eq!(agent.name, "Lena Marsh");
        assert_eq!(
            crate::auth::tests::opened_with(&db, token).await,
            "openid_connect"
        );

        let (status, signed_out) = sign_out(&state, &session).await;
        assert_eq!(status, StatusCode::OK);
        assert!(signed_in_agent(&state, token).await.is_none());
        let to =
            url::Url::parse(signed_out["identity_provider_sign_out"].as_str().unwrap()).unwrap();
        assert!(
            to.as_str()
                .starts_with(&format!("{ISSUER}/protocol/openid-connect/logout?")),
            "{to}"
        );
        let query: std::collections::HashMap<_, _> = to.query_pairs().into_owned().collect();
        assert_eq!(query["post_logout_redirect_uri"], "http://127.0.0.1:8080/");
        assert_eq!(query["client_id"], "hd-core");
        assert!(!query["id_token_hint"].is_empty());
        let back = keycloak.get(to.as_str()).send().await.unwrap();
        assert!(
            back.status().is_redirection(),
            "{}",
            back.text().await.unwrap()
        );
        assert_eq!(back.headers()[header::LOCATION], "http://127.0.0.1:8080/");

        // Keycloak no longer knows Lena: it asks for her password.
        let again = get(&state, "/api/session/identity-provider", None).await;
        let page = keycloak.get(&again.location).send().await.unwrap();
        assert_eq!(page.status(), StatusCode::OK);
        assert!(page.text().await.unwrap().contains("kc-form-login"));
    }

    /// With local sign-in off, agents still sign in through Keycloak, and sessions opened there
    /// outlive the switch.
    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn agents_sign_in_through_keycloak_with_local_sign_in_off(db: PgPool) {
        let state = state(&db);
        let lena = agent(&db, "lena.marsh@example.com", "Lena").await;
        let before = sign_in_as(&state, "lena").await;
        let before = before.cookie("hd_session").expect("a session");
        crate::local_sign_in::switch_off(&db, true).await.unwrap();

        let token = before.trim_start_matches("hd_session=");
        let still = signed_in_agent(&state, token).await.unwrap();
        assert_eq!(still.id, lena);
        let after = sign_in_as(&state, "lena").await;
        assert_eq!(after.location, "/");
        let session = after.cookie("hd_session").expect("a session");
        let token = session.trim_start_matches("hd_session=");
        let agent = signed_in_agent(&state, token).await.unwrap();
        assert_eq!(agent.id, lena);
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn the_return_needs_the_browser_that_set_out_a_fresh_state_and_the_nonce(db: PgPool) {
        let state = state(&db);
        agent(&db, "lena.marsh@example.com", "Lena").await;
        let failed = "/?sign_in_error=failed";

        // Without the cookie of the browser that set out, or with another sign-in's.
        let begun = get(&state, "/api/session/identity-provider", None).await;
        let other = get(&state, "/api/session/identity-provider", None).await;
        let back = path_of(&at_keycloak(&browser(), &begun.location, "lena").await);
        assert_eq!(get(&state, &back, None).await.location, failed);
        let other_cookie = other.cookie("hd_sign_in_state").unwrap();
        assert_eq!(
            get(&state, &back, Some(&other_cookie)).await.location,
            failed
        );

        // A state is used once.
        let begun = get(&state, "/api/session/identity-provider", None).await;
        let cookie = begun.cookie("hd_sign_in_state").unwrap();
        let back = path_of(&at_keycloak(&browser(), &begun.location, "lena").await);
        assert_eq!(get(&state, &back, Some(&cookie)).await.location, "/");
        assert_eq!(get(&state, &back, Some(&cookie)).await.location, failed);

        // The ID token must carry the nonce the sign-in set out with.
        let begun = get(&state, "/api/session/identity-provider", None).await;
        let cookie = begun.cookie("hd_sign_in_state").unwrap();
        let back = path_of(&at_keycloak(&browser(), &begun.location, "lena").await);
        sqlx::query("UPDATE identity_provider_sign_ins SET nonce = 'another-nonce'")
            .execute(&db)
            .await
            .unwrap();
        let refused = get(&state, &back, Some(&cookie)).await;
        assert_eq!(refused.location, failed);
        assert!(refused.cookie("hd_session").is_none());

        // The provider's own refusal, such as the agent cancelling there.
        let begun = get(&state, "/api/session/identity-provider", None).await;
        let cookie = begun.cookie("hd_sign_in_state").unwrap();
        let query: std::collections::HashMap<_, _> = url::Url::parse(&begun.location)
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect();
        let cancelled = format!(
            "{}?error=access_denied&state={}",
            crate::oidc::CALLBACK_PATH,
            query["state"]
        );
        assert_eq!(
            get(&state, &cancelled, Some(&cookie)).await.location,
            failed
        );

        let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(sessions, 1);
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn keycloak_sign_ins_are_refused_with_the_reason(db: PgPool) {
        let state = state(&db);
        // Otto's address is not verified at Keycloak; Nadia is not an agent; Piet was
        // deactivated.
        agent(&db, "ada@helpdesk.test", "Ada").await;
        agent(&db, "otto.vale@example.com", "Otto").await;
        let piet = agent(&db, "piet.oak@example.com", "Piet").await;
        crate::agents::deactivate(
            &db,
            &crate::clock::Clock::system(),
            &Grant::command_line(),
            None,
            piet,
        )
        .await
        .unwrap();
        for (user, reason) in [
            ("otto", "email_not_verified"),
            ("nadia", "not_an_agent"),
            ("piet", "deactivated"),
        ] {
            let answer = sign_in_as(&state, user).await;
            assert_eq!(answer.status, StatusCode::SEE_OTHER);
            assert_eq!(
                answer.location,
                format!("/?sign_in_error={reason}"),
                "{user}"
            );
            assert!(answer.cookie("hd_session").is_none());
        }
        let agents: i64 = sqlx::query_scalar("SELECT count(*) FROM agents")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(agents, 3);
        let still_deactivated: bool =
            sqlx::query_scalar("SELECT deactivated_at IS NOT NULL FROM agents WHERE id = $1")
                .bind(piet)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(still_deactivated);
    }

    /// The agent with the address, as stored: name, role, whether they have a local password,
    /// and the Keycloak identity they are linked to.
    async fn stored_agent(db: &PgPool, email: &str) -> (String, String, bool, Option<String>) {
        sqlx::query_as(
            "SELECT a.name, r.name, a.password_hash IS NOT NULL, i.subject
             FROM agents a JOIN roles r ON r.id = a.role_id
                 LEFT JOIN agent_identities i ON i.agent_id = a.id AND i.issuer = $2
             WHERE a.email = $1",
        )
        .bind(email)
        .bind(ISSUER)
        .fetch_one(db)
        .await
        .unwrap()
    }

    async fn agent_count(db: &PgPool) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM agents")
            .fetch_one(db)
            .await
            .unwrap()
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_first_sign_in_in_the_keycloak_group_makes_an_agent(db: PgPool) {
        let _log = show_the_log();
        let state = state_with_group(&db, GROUP, "groups");
        agent(&db, "ada@helpdesk.test", "Ada").await;

        let answer = sign_in_as(&state, "lena").await;
        assert_eq!(answer.location, "/");
        let token = answer.cookie("hd_session").expect("a session");
        let lena = signed_in_agent(&state, token.trim_start_matches("hd_session="))
            .await
            .unwrap();
        assert_eq!(lena.email, "lena.marsh@example.com");
        assert_eq!(
            stored_agent(&db, "lena.marsh@example.com").await,
            (
                "Lena Marsh".to_owned(),
                "Agent".to_owned(),
                false,
                Some(LENA.to_owned())
            )
        );

        // Otto's address is not verified at Keycloak; nobody has it, so it is his new agent's.
        assert_eq!(sign_in_as(&state, "otto").await.location, "/");
        assert_eq!(
            stored_agent(&db, "otto.vale@example.com").await,
            (
                "Otto Vale".to_owned(),
                "Agent".to_owned(),
                false,
                Some(OTTO.to_owned())
            )
        );

        // Signing in again finds the same agents.
        assert_eq!(sign_in_as(&state, "lena").await.location, "/");
        assert_eq!(agent_count(&db).await, 3);
    }

    /// An agent made at their first sign-in gets the installation's default customer access: set
    /// to none, they see no customer until given some.
    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_first_sign_in_in_the_keycloak_group_gets_the_default_customer_access(db: PgPool) {
        let _log = show_the_log();
        let state = state_with_group(&db, GROUP, "groups");
        let admin = crate::http::tests::Client::new(&db)
            .await
            .in_state(state.clone());
        crate::testing::customer(&db, "Brightfield").await;
        let (status, body) = admin
            .call(
                "PUT",
                "/api/admin/agents/default-customer-access",
                Some(serde_json::json!({"kind": "none"})),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

        let answer = sign_in_as(&state, "lena").await;
        assert_eq!(answer.location, "/");
        let token = answer.cookie("hd_session").expect("a session");
        let lena = signed_in_agent(&state, token.trim_start_matches("hd_session="))
            .await
            .unwrap();
        assert_eq!(
            lena.customer_access,
            crate::customer_access::CustomerAccess::Only(vec![])
        );
        let agents = admin.get("/api/admin/agents").await;
        let listed = agents
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["email"] == "lena.marsh@example.com")
            .unwrap_or_else(|| panic!("Lena is not listed: {agents}"));
        assert_eq!(
            listed["customer_access"],
            serde_json::json!({"kind": "list", "customers": []})
        );
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn keycloak_sign_ins_outside_the_authorized_group_are_refused(db: PgPool) {
        let _log = show_the_log();
        // Nadia is an agent, but not in the group at Keycloak.
        agent(&db, "nadia.quist@example.com", "Nadia").await;
        let not_in_group = "/?sign_in_error=not_in_authorized_group";
        let answer = sign_in_as(&state_with_group(&db, GROUP, "groups"), "nadia").await;
        assert_eq!(answer.location, not_in_group);
        assert!(answer.cookie("hd_session").is_none());

        // Keycloak sends no `roles` claim: looked for there, nobody is in the group, not even an
        // agent who is in it under `groups`.
        agent(&db, "lena.marsh@example.com", "Lena").await;
        let roles = state_with_group(&db, GROUP, "roles");
        assert_eq!(sign_in_as(&roles, "lena").await.location, not_in_group);
        // Another group's name: Lena is not in it.
        let other = state_with_group(&db, "helpdesk-admins", "groups");
        assert_eq!(sign_in_as(&other, "lena").await.location, not_in_group);

        assert_eq!(agent_count(&db).await, 2);
        let (linked, sessions): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM agent_identities), (SELECT count(*) FROM agent_sessions)",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!((linked, sessions), (0, 0));
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_deactivated_agent_in_the_keycloak_group_is_refused_and_not_recreated(db: PgPool) {
        let _log = show_the_log();
        let state = state_with_group(&db, GROUP, "groups");
        agent(&db, "ada@helpdesk.test", "Ada").await;
        let piet = agent(&db, "piet.oak@example.com", "Piet").await;
        crate::agents::deactivate(
            &db,
            &crate::clock::Clock::system(),
            &Grant::command_line(),
            None,
            piet,
        )
        .await
        .unwrap();
        let answer = sign_in_as(&state, "piet").await;
        assert_eq!(answer.location, "/?sign_in_error=deactivated");
        assert!(answer.cookie("hd_session").is_none());
        assert_eq!(agent_count(&db).await, 2);
        let still_deactivated: bool =
            sqlx::query_scalar("SELECT deactivated_at IS NOT NULL FROM agents WHERE id = $1")
                .bind(piet)
                .fetch_one(&db)
                .await
                .unwrap();
        assert!(still_deactivated);
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_linked_agent_is_found_by_the_identifier_after_the_email_changed(db: PgPool) {
        let state = state(&db);
        // Lena was linked when her address was another one.
        let lena = agent(&db, "lena.old@example.com", "Lena Old").await;
        sqlx::query("INSERT INTO agent_identities (issuer, subject, agent_id) VALUES ($1, $2, $3)")
            .bind(ISSUER)
            .bind(LENA)
            .bind(lena)
            .execute(&db)
            .await
            .unwrap();
        let answer = sign_in_as(&state, "lena").await;
        assert_eq!(answer.location, "/");
        let (name, email): (String, String) =
            sqlx::query_as("SELECT name, email FROM agents WHERE id = $1")
                .bind(lena)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            (name.as_str(), email.as_str()),
            ("Lena Marsh", "lena.marsh@example.com")
        );
    }

    /// Otto's agent, linked to his identity at Keycloak when his address was `otto.old`.
    async fn otto_linked(db: &PgPool) -> Uuid {
        let otto = agent(db, "otto.old@example.com", "Otto").await;
        sqlx::query("INSERT INTO agent_identities (issuer, subject, agent_id) VALUES ($1, $2, $3)")
            .bind(ISSUER)
            .bind(OTTO)
            .bind(otto)
            .execute(db)
            .await
            .unwrap();
        otto
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_linked_agent_takes_over_the_address_keycloak_has_not_verified(db: PgPool) {
        let state = state(&db);
        let otto = otto_linked(&db).await;
        let answer = sign_in_as(&state, "otto").await;
        assert_eq!(answer.location, "/");
        let (name, email): (String, String) =
            sqlx::query_as("SELECT name, email FROM agents WHERE id = $1")
                .bind(otto)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            (name.as_str(), email.as_str()),
            ("Otto Vale", "otto.vale@example.com")
        );
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn an_unverified_email_of_another_agent_is_refused_at_keycloak_sign_in(db: PgPool) {
        let state = state(&db);
        let otto = otto_linked(&db).await;
        // The address Keycloak has not verified is another agent's.
        agent(&db, "otto.vale@example.com", "Someone else").await;
        let answer = sign_in_as(&state, "otto").await;
        assert_eq!(answer.location, "/?sign_in_error=email_of_another_agent");
        assert!(answer.cookie("hd_session").is_none());
        let email: String = sqlx::query_scalar("SELECT email FROM agents WHERE id = $1")
            .bind(otto)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(email, "otto.old@example.com");
    }

    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn an_email_of_another_agent_is_refused_at_keycloak_sign_in(db: PgPool) {
        let state = state(&db);
        // Lena is linked; her address at Keycloak is now Sam's agent's.
        let lena = agent(&db, "lena.old@example.com", "Lena").await;
        sqlx::query("INSERT INTO agent_identities (issuer, subject, agent_id) VALUES ($1, $2, $3)")
            .bind(ISSUER)
            .bind(LENA)
            .bind(lena)
            .execute(&db)
            .await
            .unwrap();
        agent(&db, "lena.marsh@example.com", "Sam").await;
        let answer = sign_in_as(&state, "lena").await;
        assert_eq!(answer.location, "/?sign_in_error=email_of_another_agent");
        assert!(answer.cookie("hd_session").is_none());
    }

    /// A provider on this machine whose configuration names `end_session` as its end-session
    /// endpoint, or none: its issuer.
    pub(in crate::http) async fn provider_offering(end_session: Option<&str>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let issuer = format!("http://{}", listener.local_addr().unwrap());
        let mut configuration = serde_json::json!({
            "issuer": issuer,
            "authorization_endpoint": format!("{issuer}/auth"),
            "token_endpoint": format!("{issuer}/token"),
            "jwks_uri": format!("{issuer}/keys"),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["RS256"],
        });
        if let Some(endpoint) = end_session {
            configuration["end_session_endpoint"] = endpoint.into();
        }
        let app = axum::Router::new()
            .route(
                "/.well-known/openid-configuration",
                axum::routing::get(move || async move { axum::Json(configuration) }),
            )
            .route(
                "/keys",
                axum::routing::get(|| async { axum::Json(serde_json::json!({"keys": []})) }),
            );
        tokio::spawn(async move { axum::serve(listener, app).await });
        issuer
    }

    /// Lena signed in through the provider of `state`, whose ID token was `lena-id-token`: her
    /// session's cookie.
    async fn lena_through(state: &AppState) -> String {
        let issuer = state
            .identity_provider
            .as_ref()
            .unwrap()
            .issuer()
            .to_owned();
        let lena = crate::identities::Identity {
            issuer,
            subject: LENA.to_owned(),
            email: Some("lena.marsh@example.com".to_owned()),
            email_verified: true,
            name: Some("Lena Marsh".to_owned()),
            authorized_group: crate::identities::AuthorizedGroup::NotConfigured,
            id_token: Some(crate::auth::IdToken::new("lena-id-token".to_owned())),
        };
        let signed_in = crate::identities::sign_in(&state.db, &lena, state.session_limits.now())
            .await
            .unwrap()
            .unwrap();
        format!("hd_session={}", signed_in.token)
    }

    /// Signing out of a session opened through the provider sends the browser to end the
    /// provider's session too, when the provider offers an end-session endpoint and the session
    /// is live; otherwise, and when the provider cannot be reached, only the help desk's ends.
    #[sqlx::test]
    async fn signing_out_ends_the_provider_s_session_where_it_offers_it(db: PgPool) {
        agent(&db, "lena.marsh@example.com", "Lena").await;
        let offering = state_with_issuer(
            &db,
            &provider_offering(Some("http://127.0.0.1:9/logout?realm=staff")).await,
        );
        let session = lena_through(&offering).await;
        let (status, signed_out) = sign_out(&offering, &session).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            signed_out,
            serde_json::json!({"identity_provider_sign_out":
                "http://127.0.0.1:9/logout?realm=staff&id_token_hint=lena-id-token\
                 &client_id=hd-core&post_logout_redirect_uri=http%3A%2F%2F127.0.0.1%3A8080%2F"})
        );
        let token = session.trim_start_matches("hd_session=");
        assert!(signed_in_agent(&offering, token).await.is_none());
        // Signing out twice finds no session, and nothing to end at the provider.
        let again = sign_out(&offering, &session).await;
        assert_eq!(
            again,
            (
                StatusCode::OK,
                serde_json::json!({"identity_provider_sign_out": null})
            )
        );

        // A session that ended on its own ends only the help desk's.
        let session = lena_through(&offering).await;
        offering
            .session_limits
            .clock()
            .advance(std::time::Duration::from_secs(60 * 60));
        let ended = sign_out(&offering, &session).await.1;
        assert_eq!(
            ended,
            serde_json::json!({"identity_provider_sign_out": null})
        );

        let not_offering = state_with_issuer(&db, &provider_offering(None).await);
        let session = lena_through(&not_offering).await;
        let signed_out = sign_out(&not_offering, &session).await.1;
        assert_eq!(
            signed_out,
            serde_json::json!({"identity_provider_sign_out": null})
        );
        let token = session.trim_start_matches("hd_session=");
        assert!(signed_in_agent(&not_offering, token).await.is_none());

        let unreachable = state_with_issuer(&db, "http://127.0.0.1:9/realms/nowhere");
        let session = lena_through(&unreachable).await;
        let signed_out = sign_out(&unreachable, &session).await;
        assert_eq!(
            signed_out,
            (
                StatusCode::OK,
                serde_json::json!({"identity_provider_sign_out": null})
            )
        );
        let token = session.trim_start_matches("hd_session=");
        assert!(signed_in_agent(&unreachable, token).await.is_none());
    }

    /// Each refusal reaches the sign-in page as its own reason, the one the UI shows a message
    /// for (`providerErrors` in web/src/App.tsx).
    #[test]
    fn each_refusal_has_its_own_reason_on_the_sign_in_page() {
        use crate::identities::Refusal;
        assert_eq!(
            [
                Refusal::NotInAuthorizedGroup,
                Refusal::NoEmail,
                Refusal::EmailNotVerified,
                Refusal::NotAnAgent,
                Refusal::Deactivated,
                Refusal::EmailOfAnotherAgent,
            ]
            .map(Refusal::code),
            [
                "not_in_authorized_group",
                "no_email",
                "email_not_verified",
                "not_an_agent",
                "deactivated",
                "email_of_another_agent",
            ]
        );
    }

    /// Sign-ins under way from `address`, ending in `minutes` (negative: ended).
    async fn pending(db: &PgPool, address: &str, count: i64, minutes: i32) {
        sqlx::query(
            "INSERT INTO identity_provider_sign_ins
                 (state_hash, nonce, pkce_verifier, side, address, expires_at)
             SELECT sha256(gen_random_uuid()::text::bytea), 'n', 'v', 'agents', $1,
                    now() + make_interval(mins => $3)
             FROM generate_series(1, $2)",
        )
        .bind(address)
        .bind(count)
        .bind(minutes)
        .execute(db)
        .await
        .unwrap();
    }

    /// Sign-ins under way from `address`, and ended ones from anywhere.
    async fn pending_and_ended(db: &PgPool, address: &str) -> (i64, i64) {
        sqlx::query_as(
            "SELECT count(*) FILTER (WHERE address = $1 AND expires_at > now()),
                    count(*) FILTER (WHERE expires_at <= now())
             FROM identity_provider_sign_ins",
        )
        .bind(address)
        .fetch_one(db)
        .await
        .unwrap()
    }

    /// Setting a sign-in out costs a row and a call to the provider, for anyone: an address has
    /// a bounded number under way, and ended ones are deleted.
    #[sqlx::test]
    async fn sign_ins_under_way_are_limited_per_address_and_ended_ones_deleted(db: PgPool) {
        // A provider that does not answer: a sign-in allowed to set out comes back failed.
        let state = state_with_issuer(&db, "http://127.0.0.1:9/realms/nowhere");
        pending(&db, "192.0.2.7", 20, 5).await;
        pending(&db, "198.51.100.4", 3, -1).await;

        let refused = get_from(&state, "/api/session/identity-provider", None, "192.0.2.7").await;
        assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
        let wait: u64 = refused.retry_after.clone().unwrap().parse().unwrap();
        assert!((1..=300).contains(&wait), "{wait}");
        assert!(refused.cookie("hd_sign_in_state").is_none());

        // Another address may set out; the provider not answering, nothing stays under way.
        let other = get_from(
            &state,
            "/api/session/identity-provider",
            None,
            "203.0.113.9",
        )
        .await;
        assert_eq!(other.location, "/?sign_in_error=failed");
        assert_eq!(pending_and_ended(&db, "203.0.113.9").await, (0, 0));
        // The ended ones are gone, the 20 under way stay.
        assert_eq!(pending_and_ended(&db, "192.0.2.7").await, (20, 0));
    }

    /// What signing in through the provider last did, as the agents who view its state see it.
    async fn activity(admin: &crate::http::tests::Client) -> serde_json::Value {
        let state = admin.get("/api/admin/identity-provider").await;
        state["openid_connect"]["activity"].clone()
    }

    #[test]
    fn the_provider_s_errors_are_recorded_without_the_client_s_secret() {
        let config = crate::oidc::Config::from_settings(
            crate::oidc::keycloak::settings(
                "https://login.example.com/realms/staff",
                "hd-core",
                "invented-secret",
            ),
            Some("https://helpdesk.example.com"),
        )
        .unwrap()
        .unwrap();
        let (_, activity) = super::connect(config).unwrap();
        activity.failed(&anyhow::anyhow!(
            "client hd-core with invented-secret refused"
        ));
        let recorded = activity.snapshot();
        assert_eq!(recorded.server, "https://login.example.com/realms/staff");
        assert_eq!(
            recorded.last_error.as_deref(),
            Some("client hd-core with *** refused")
        );
    }

    /// A provider that cannot be reached shows as failing; what a browser brings back to the
    /// callback, which anyone can make up, says nothing of the provider and is not recorded.
    #[sqlx::test]
    async fn the_provider_s_state_shows_its_failures_not_what_browsers_bring(db: PgPool) {
        let state = state_with_issuer(&db, "http://127.0.0.1:9/realms/nowhere");
        let admin = crate::http::tests::Client::new(&db)
            .await
            .in_state(state.clone());
        let callback = crate::oidc::CALLBACK_PATH;
        for (made_up, cookie) in [
            ("?error=server_error&state=s", None),
            ("?code=c", None),
            ("?code=c&state=s", None),
            ("?code=c&state=s", Some("hd_sign_in_state=s")),
        ] {
            let back = get(&state, &format!("{callback}{made_up}"), cookie).await;
            assert_eq!(back.location, "/?sign_in_error=failed", "{made_up}");
        }
        // Nor is a failure of the help desk's own database, which says nothing of the provider
        // either.
        let unreachable = sqlx::postgres::PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_secs(1))
            .connect_lazy("postgres://hd:hd@127.0.0.1:9/hd")
            .unwrap();
        let broken = AppState {
            db: unreachable,
            ..state.clone()
        };
        let back = get(
            &broken,
            &format!("{callback}?code=c&state=s"),
            Some("hd_sign_in_state=s"),
        )
        .await;
        assert_eq!(back.location, "/?sign_in_error=failed");
        let nothing = activity(&admin).await;
        assert!(
            nothing["last_error"].is_null() && nothing["last_success_at"].is_null(),
            "{nothing}"
        );

        let begun = get(&state, "/api/session/identity-provider", None).await;
        assert_eq!(begun.location, "/?sign_in_error=failed");
        let failing = activity(&admin).await;
        let error = failing["last_error"].as_str().unwrap_or_default();
        assert!(
            error.contains("identity provider's configuration"),
            "{failing}"
        );
        assert!(failing["last_error_at"].is_string(), "{failing}");
    }

    /// The cookies a step set, each as its whole line, and where it sends the browser.
    fn answered(
        jar: axum_extra::extract::cookie::CookieJar,
        redirect: axum::response::Redirect,
    ) -> (Vec<String>, String) {
        use axum::response::IntoResponse;
        let response = (jar, redirect).into_response();
        let cookies = response
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap().to_owned())
            .collect();
        let location = response.headers()[header::LOCATION].to_str().unwrap();
        (cookies, location.to_owned())
    }

    /// Each step goes by the side of the provider it is given, here one beside the agents': a
    /// provider that cannot be reached sends the browser back to that side's sign-in page, shown
    /// as failing in that provider's record; and a return removes that side's state cookie, under
    /// that side's path.
    #[sqlx::test]
    async fn the_steps_follow_the_side_of_the_provider_they_are_given(db: PgPool) {
        use axum_extra::extract::cookie::CookieJar;

        // A port nothing listens on any more.
        let closed = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let issuer = format!("http://127.0.0.1:{closed}/realms/customers");
        let other = crate::oidc::other_side::config(&issuer);
        let (provider, activity) = super::connect(other).unwrap();
        let address = "203.0.113.9".parse().unwrap();

        let (jar, failed) = super::set_out(
            &db,
            &provider,
            Some(&activity),
            address,
            &axum::http::HeaderMap::new(),
            CookieJar::new(),
        )
        .await
        .unwrap();
        let (cookies, location) = answered(jar, failed);
        assert_eq!(location, "/other/?sign_in_error=failed");
        assert!(cookies.is_empty(), "{cookies:?}");
        let recorded = activity.snapshot();
        assert!(recorded.last_error.is_some(), "{recorded:?}");
        assert_eq!(recorded.server, issuer);

        // As the browser brings it back.
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(header::COOKIE, "hd_other_sign_in_state=s".parse().unwrap());
        let kept = CookieJar::from_headers(&headers);
        let query = crate::oidc::CallbackQuery {
            code: Some("c".to_owned()),
            state: Some("another".to_owned()),
            error: None,
        };
        let (jar, back) = super::come_back(&db, &provider, Some(&activity), kept, &query).await;
        let Err(failed) = back else {
            panic!("a state the browser did not set out with signed someone in");
        };
        let (cookies, location) = answered(jar, failed);
        assert_eq!(location, "/other/?sign_in_error=failed");
        assert!(
            cookies
                .iter()
                .any(|c| c.starts_with("hd_other_sign_in_state=;")
                    && c.contains("Path=/api/other/identity-provider")),
            "{cookies:?}"
        );
        assert!(!cookies.iter().any(|c| c.starts_with("hd_sign_in_state")));
    }

    /// Setting a sign-in out at a provider of another side keeps its state in that side's
    /// cookie, under that side's path, and has the provider send the browser back to that side's
    /// callback.
    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn a_sign_in_set_out_at_another_side_s_provider_keeps_to_that_side(db: PgPool) {
        let other = crate::oidc::other_side::config(ISSUER);
        let (provider, activity) = super::connect(other).unwrap();
        let address = "203.0.113.9".parse().unwrap();
        let (jar, redirect) = super::set_out(
            &db,
            &provider,
            Some(&activity),
            address,
            &axum::http::HeaderMap::new(),
            axum_extra::extract::cookie::CookieJar::new(),
        )
        .await
        .unwrap();
        let (cookies, location) = answered(jar, redirect);
        let url = url::Url::parse(&location).unwrap();
        assert!(url.as_str().starts_with(ISSUER), "{url}");
        let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(
            query["redirect_uri"],
            "http://127.0.0.1:8080/api/other/identity-provider/callback"
        );
        let [cookie] = cookies.as_slice() else {
            panic!("one cookie: {cookies:?}");
        };
        assert!(
            cookie.starts_with(&format!("hd_other_sign_in_state={};", query["state"])),
            "{cookie}"
        );
        assert!(
            cookie
                .split("; ")
                .any(|part| part == "Path=/api/other/identity-provider"),
            "{cookie}"
        );
    }

    /// A client secret Keycloak does not accept fails at the code's exchange, which is shown
    /// without the secret; a sign-in Keycloak confirms shows the provider working.
    #[sqlx::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn the_provider_s_state_follows_sign_ins_at_keycloak(db: PgPool) {
        agent(&db, "lena.marsh@example.com", "Lena").await;
        let wrong = state_from(
            &db,
            crate::oidc::keycloak::settings(ISSUER, "hd-core", "not-the-client-secret"),
        );
        let admin = crate::http::tests::Client::new(&db)
            .await
            .in_state(wrong.clone());
        let refused = sign_in_as(&wrong, "lena").await;
        assert_eq!(refused.location, "/?sign_in_error=failed");
        let failing = activity(&admin).await;
        let error = failing["last_error"].as_str().unwrap_or_default();
        assert!(error.contains("exchanging the code"), "{failing}");
        assert!(failing["last_success_at"].is_null(), "{failing}");
        assert!(!failing.to_string().contains("not-the-client-secret"));

        let right = state(&db);
        let admin = admin.in_state(right.clone());
        assert_eq!(sign_in_as(&right, "lena").await.location, "/");
        let working = activity(&admin).await;
        assert!(working["last_success_at"].is_string(), "{working}");
        assert!(working["last_error"].is_null(), "{working}");
    }
}
