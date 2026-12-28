//! How long an agent's session lasts (ADR 0013): it ends with the browser, after a time without
//! the agent's activity, and at a maximum from sign-in, the same however it was opened.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use sqlx::PgPool;
use tower::ServiceExt;

use super::connection_from;
use crate::http::{AppState, router};
use crate::roles::Grant;

/// Ada, an agent with a local password.
async fn ada(db: &PgPool) {
    crate::agents::add(
        db,
        &Grant::command_line(),
        "ada@northgate.test",
        "Ada",
        None,
        Some("ada's password"),
    )
    .await
    .unwrap();
}

/// Signs Ada in with her password through the API: the `Set-Cookie` line of the session.
async fn sign_in(state: &AppState) -> String {
    let body = serde_json::json!({"email": "ada@northgate.test", "password": "ada's password"});
    let response = router(state.clone())
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/session")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(connection_from("192.0.2.1"))
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    session_set_cookie(response.headers()).expect("a session cookie")
}

/// The `Set-Cookie` line that sets the session cookie, if any.
pub(crate) fn session_set_cookie(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|line| line.starts_with(&format!("{}=", crate::auth::SESSION_COOKIE)))
}

/// Asserts that the cookie ends with the browser: no `Max-Age` nor `Expires`, as the browser
/// would otherwise keep it after it closes.
pub(crate) fn assert_ends_with_the_browser(set_cookie: &str) {
    let attributes: Vec<String> = set_cookie
        .split(';')
        .skip(1)
        .map(|part| part.trim().to_lowercase())
        .collect();
    assert!(
        !attributes
            .iter()
            .any(|a| a.starts_with("max-age") || a.starts_with("expires")),
        "{set_cookie}"
    );
    for kept in ["httponly", "secure", "samesite=lax", "path=/"] {
        assert!(attributes.iter().any(|a| a == kept), "{kept}: {set_cookie}");
    }
}

/// The cookie to send back, from the `Set-Cookie` line that set it.
fn cookie_of(set_cookie: &str) -> String {
    set_cookie.split(';').next().unwrap().to_owned()
}

/// Who asks: the agent, or the UI on its own, as its periodic refreshes do.
#[derive(Clone, Copy)]
enum By {
    Agent,
    Refresh,
}

/// Asks the core for `uri` with the session `cookie`: the status and the body.
async fn get(state: &AppState, uri: &str, cookie: &str, by: By) -> (StatusCode, serde_json::Value) {
    send(state, "GET", uri, cookie, None, by).await
}

/// Sends `method` to `uri` with the session `cookie` and a JSON `body`, if any: the status and the
/// body of the answer.
async fn send(
    state: &AppState,
    method: &str,
    uri: &str,
    cookie: &str,
    body: Option<serde_json::Value>,
    by: By,
) -> (StatusCode, serde_json::Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, cookie)
        .extension(connection_from("192.0.2.1"));
    if let By::Refresh = by {
        request = request.header(crate::http::REFRESH_HEADER, "1");
    }
    let body = match body {
        Some(json) => {
            request = request.header(header::CONTENT_TYPE, "application/json");
            Body::from(json.to_string())
        }
        None => Body::empty(),
    };
    let response = router(state.clone())
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = http_body_util::BodyExt::collect(response.into_body())
        .await
        .unwrap()
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// Moves the core's clock forward by `minutes`.
fn later(state: &AppState, minutes: u64) {
    state
        .session_limits
        .clock()
        .advance(std::time::Duration::from_secs(minutes * 60));
}

/// What the core answers to a request without a session.
async fn unknown(state: &AppState) -> (StatusCode, serde_json::Value) {
    get(
        state,
        "/api/session",
        "hd_session=nobody-has-this",
        By::Agent,
    )
    .await
}

#[sqlx::test]
async fn a_password_s_session_cookie_ends_with_the_browser(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    assert_ends_with_the_browser(&sign_in(&state).await);
}

/// Each request of the agent's starts the time without activity again; after 60 minutes without
/// any the session has ended, and is refused as one the core does not know.
#[sqlx::test]
async fn a_session_ends_after_an_hour_without_the_agent_s_activity(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    let session = cookie_of(&sign_in(&state).await);
    for _ in 0..3 {
        later(&state, 59);
        let (status, _) = get(&state, "/api/tickets", &session, By::Agent).await;
        assert_eq!(status, StatusCode::OK);
    }
    later(&state, 60);
    let ended = get(&state, "/api/session", &session, By::Agent).await;
    assert_eq!(ended.0, StatusCode::UNAUTHORIZED);
    assert_eq!(ended, unknown(&state).await);
    // Ended for good: a request straight after does not bring it back.
    let (status, _) = get(&state, "/api/session", &session, By::Agent).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// However active the agent, a session ends 10 hours after the sign-in.
#[sqlx::test]
async fn a_session_ends_ten_hours_after_the_sign_in(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    let session = cookie_of(&sign_in(&state).await);
    for _ in 0..10 {
        later(&state, 59);
        let (status, _) = get(&state, "/api/session", &session, By::Agent).await;
        assert_eq!(status, StatusCode::OK);
    }
    // 9 hours and 50 minutes after the sign-in, then 10 hours.
    later(&state, 10);
    let ended = get(&state, "/api/session", &session, By::Agent).await;
    assert_eq!(ended, unknown(&state).await);
}

/// The refreshes the UI makes on its own say so, and do not keep the session open; they still
/// need a live session.
#[sqlx::test]
async fn the_ui_s_own_refreshes_are_no_activity(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    let session = cookie_of(&sign_in(&state).await);
    for _ in 0..5 {
        later(&state, 10);
        for uri in [
            "/api/session",
            "/api/tickets",
            "/api/inbox",
            "/api/inbox/count",
            "/api/tickets/at-risk-count",
            "/api/session/time-left",
        ] {
            let (status, _) = get(&state, uri, &session, By::Refresh).await;
            assert_eq!(status, StatusCode::OK, "{uri}");
        }
    }
    later(&state, 10);
    let ended = get(&state, "/api/tickets", &session, By::Refresh).await;
    assert_eq!(ended.0, StatusCode::UNAUTHORIZED);
    // Nor does the agent bring it back.
    let (status, _) = get(&state, "/api/tickets", &session, By::Agent).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Saving a draft is the agent's activity, though the UI saves it as they type, without a click:
/// writing a long reply keeps the session open.
#[sqlx::test]
async fn saving_a_draft_is_activity(db: PgPool) {
    ada(&db).await;
    let brightfield = crate::testing::customer(&db, "Brightfield").await;
    let state = AppState::for_tests(&db);
    let session = cookie_of(&sign_in(&state).await);
    let new_ticket = serde_json::json!({"customer_id": brightfield, "title": "Printer jammed"});
    let (status, opened) = send(
        &state,
        "POST",
        "/api/tickets",
        &session,
        Some(new_ticket),
        By::Agent,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let draft = format!("/api/tickets/{}/draft", opened["number"]);
    let mut reply = String::from("Dear Ada,");
    for _ in 0..3 {
        later(&state, 59);
        reply.push_str(" the toner");
        let body = serde_json::json!({"mode": "reply", "body": reply});
        let (status, _) = send(&state, "PUT", &draft, &session, Some(body), By::Agent).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    later(&state, 59);
    let (status, _) = get(&state, "/api/session", &session, By::Refresh).await;
    assert_eq!(status, StatusCode::OK);
}

/// Ended sessions are deleted, with the ID token a sign-in through the identity provider kept;
/// live ones stay.
#[sqlx::test]
async fn ended_sessions_are_deleted_with_their_id_tokens(db: PgPool) {
    ada(&db).await;
    crate::agents::add(
        &db,
        &Grant::command_line(),
        "lena.marsh@example.com",
        "Lena Marsh",
        None,
        None,
    )
    .await
    .unwrap();
    let state = AppState::for_tests(&db);
    let lena = crate::identities::Identity {
        issuer: "https://login.example.com/realms/staff".to_owned(),
        subject: "lena".to_owned(),
        email: Some("lena.marsh@example.com".to_owned()),
        email_verified: true,
        name: None,
        authorized_group: crate::identities::AuthorizedGroup::NotConfigured,
        id_token: Some(crate::auth::IdToken::new("lena-id-token".to_owned())),
    };
    let through_provider = crate::identities::sign_in(&db, &lena, state.session_limits.now())
        .await
        .unwrap()
        .unwrap();
    let ada = cookie_of(&sign_in(&state).await);
    let stored = async || -> (i64, i64) {
        sqlx::query_as("SELECT count(*), count(id_token) FROM agent_sessions")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    assert_eq!(stored().await, (2, 1));

    // Ada goes on working; Lena's session ends without her activity.
    later(&state, 50);
    assert_eq!(
        get(&state, "/api/session", &ada, By::Agent).await.0,
        StatusCode::OK
    );
    crate::auth::forget_ended_sessions(&db, &state.session_limits).await;
    assert_eq!(stored().await, (2, 1), "both live");
    later(&state, 10);
    crate::auth::forget_ended_sessions(&db, &state.session_limits).await;
    assert_eq!(stored().await, (1, 0), "Lena's has ended");
    let lena_session = format!("hd_session={}", through_provider.token);
    assert_eq!(
        get(&state, "/api/session", &lena_session, By::Agent).await,
        unknown(&state).await
    );
    assert_eq!(
        get(&state, "/api/session", &ada, By::Agent).await.0,
        StatusCode::OK
    );
}

/// The core says how long the session has left before each limit, for the UI to warn in every
/// tab; asking without saying it is a refresh is activity, which is how the agent stays signed in.
#[sqlx::test]
async fn the_core_says_how_long_the_session_has_left(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    let session = cookie_of(&sign_in(&state).await);
    let time_left = |by| get(&state, "/api/session/time-left", &session, by);
    assert_eq!(
        time_left(By::Refresh).await,
        (
            StatusCode::OK,
            serde_json::json!({"inactivity_seconds": 3600, "maximum_seconds": 36000})
        )
    );
    later(&state, 58);
    assert_eq!(
        time_left(By::Refresh).await.1,
        serde_json::json!({"inactivity_seconds": 120, "maximum_seconds": 32520})
    );
    // Staying signed in.
    assert_eq!(
        time_left(By::Agent).await.1,
        serde_json::json!({"inactivity_seconds": 3600, "maximum_seconds": 32520})
    );
    // Another tab, with the same cookie, sees the activity of this one.
    later(&state, 1);
    assert_eq!(
        time_left(By::Refresh).await.1,
        serde_json::json!({"inactivity_seconds": 3540, "maximum_seconds": 32460})
    );
}

/// The installation sets both limits: here 5 minutes without activity and 1 hour at most.
#[sqlx::test]
async fn the_installation_sets_both_limits(db: PgPool) {
    ada(&db).await;
    let state = AppState {
        session_limits: crate::auth::SessionLimits::new(5, 1)
            .unwrap()
            .with_clock(crate::clock::Clock::test()),
        ..AppState::for_tests(&db)
    };
    let session = cookie_of(&sign_in(&state).await);
    assert_eq!(
        get(&state, "/api/session/time-left", &session, By::Refresh)
            .await
            .1,
        serde_json::json!({"inactivity_seconds": 300, "maximum_seconds": 3600})
    );
    later(&state, 5);
    let (status, _) = get(&state, "/api/session", &session, By::Agent).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Inactivity is counted in whole minutes from 5 to 8 hours, the maximum in hours from 1 to a
/// day, and the time without activity cannot outlast the maximum.
#[test]
fn the_limits_are_refused_out_of_bounds() {
    use crate::auth::SessionLimits;
    let refusal = |idle, max| SessionLimits::new(idle, max).err().map(|e| e.to_string());
    for (idle, max) in [(4, 10), (481, 24), (60, 0), (60, 25), (120, 1)] {
        assert!(refusal(idle, max).is_some(), "{idle} minutes, {max} hours");
    }
    let refused = refusal(120, 1).unwrap();
    assert!(
        refused.contains("HD_SESSION_IDLE_MINUTES") && refused.contains("HD_SESSION_MAX_HOURS"),
        "{refused}"
    );
    for (idle, max) in [(5, 1), (60, 1), (60, 10), (480, 24)] {
        assert!(SessionLimits::new(idle, max).is_ok(), "{idle}, {max}");
    }
}

/// Upgrading to sessions that end with the browser ends every session open before: their
/// cookies outlive the browser.
#[sqlx::test(migrations = false)]
async fn the_upgrade_ends_every_session_open_before(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "session limits")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let agent = crate::testing::agent(&db, "ada@northgate.test").await;
    // Written directly, as the core of before stored a session of 14 days.
    sqlx::query(
        "INSERT INTO agent_sessions (token_hash, agent_id, opened_with, expires_at)
         VALUES ($1, $2, 'password', now() + interval '14 days')",
    )
    .bind(crate::auth::token_hash("a-session-of-before"))
    .bind(agent)
    .execute(&db)
    .await
    .unwrap();

    migrator.run(&db).await.unwrap();
    let state = AppState::for_tests(&db);
    let ended = get(
        &state,
        "/api/session",
        "hd_session=a-session-of-before",
        By::Agent,
    )
    .await;
    assert_eq!(ended, unknown(&state).await);
}
