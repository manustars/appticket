//! A requester's session in the portal: apart from the agents', with its own cookie, and by their
//! limits (docs/domain-rules.md, "Portal"; ADR 0013, ADR 0017).

use axum::http::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::Client;
use crate::http::{AppState, REFRESH_HEADER};
use crate::testing;

/// Ada Fenwright, a requester of Brightfield, signed in to the portal with `ada@brightfield.test`.
async fn ada(db: &PgPool) -> (Uuid, Client) {
    let brightfield = testing::customer(db, "Brightfield").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    sqlx::query(
        "UPDATE requesters SET name = 'Ada Fenwright', portal_language = 'en' WHERE id = $1",
    )
    .bind(ada)
    .execute(db)
    .await
    .unwrap();
    (ada, Client::requester(db, "ada@brightfield.test").await)
}

/// The token of the session `client` sends, whatever the cookie's name.
fn token(client: &Client) -> &str {
    client.cookie.split_once('=').unwrap().1
}

/// Moves the core's clock forward by `minutes`.
fn later(state: &AppState, minutes: u64) {
    state
        .session_limits
        .clock()
        .advance(std::time::Duration::from_secs(minutes * 60));
}

/// What the portal answers to a request without a session.
pub(super) fn signed_out() -> (StatusCode, Value) {
    (StatusCode::UNAUTHORIZED, json!({"error": "Not signed in."}))
}

/// Asks for `uri` as one of the portal's own refreshes.
async fn refresh(client: &Client, uri: &str) -> (StatusCode, Value) {
    client
        .call_with_extra_header("GET", uri, REFRESH_HEADER, "1")
        .await
}

/// The cookie is sent to the portal's API only, never to the agents', and ends with the browser.
#[sqlx::test]
async fn the_session_cookie_goes_to_the_portal_s_api_only_and_ends_with_the_browser(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    portal
        .call(
            "POST",
            "/api/portal/sign-in-link",
            Some(json!({"address": "ada@brightfield.test", "language": "en"})),
        )
        .await;
    // The link is sent once the core has answered.
    portal.state.settle().await;
    let text: String =
        sqlx::query_scalar("SELECT body_text FROM portal_sign_in_mail WHERE to_address = $1")
            .bind("ada@brightfield.test")
            .fetch_one(&db)
            .await
            .unwrap();
    let token = text
        .split("#/sign-in/")
        .nth(1)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap();
    let (status, headers, _) = portal
        .call_with_headers(
            "POST",
            "/api/portal/session",
            Some(json!({"token": token, "language": "en"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let set_cookie = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(set_cookie.starts_with("hd_portal_session="), "{set_cookie}");
    let attributes: Vec<String> = set_cookie
        .split(';')
        .skip(1)
        .map(|part| part.trim().to_lowercase())
        .collect();
    let mut expected = ["httponly", "secure", "samesite=lax", "path=/api/portal"];
    expected.sort();
    let mut got = attributes.clone();
    got.sort();
    assert_eq!(got, expected, "no expiry, and nothing else: {set_cookie}");
}

/// The portal's calls open to anyone: asking for a link, following one, signing out, the ways to
/// sign in, and signing in through the identity provider for requesters and coming back from it.
const OPEN_PORTAL_CALLS: [(&str, &str); 6] = [
    ("POST", "/api/portal/sign-in-link"),
    ("POST", "/api/portal/session"),
    ("DELETE", "/api/portal/session"),
    ("GET", "/api/portal/session/options"),
    ("GET", "/api/portal/identity-provider"),
    ("GET", "/api/portal/identity-provider/callback"),
];

/// Every call the API's specification lists: its method, its path as listed, the URI to call, with
/// a ticket number or a UUID for each of the path's parameters, and a sample body.
fn every_call(spec: &Value) -> Vec<(String, String, String, Option<Value>)> {
    let mut calls = Vec::new();
    for (path, operations) in spec["paths"].as_object().unwrap() {
        let uri = path
            .split('/')
            .map(|segment| match segment {
                "{number}" => "1".to_owned(),
                parameter if parameter.starts_with('{') => Uuid::new_v4().to_string(),
                segment => segment.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("/");
        for (method, operation) in operations.as_object().unwrap() {
            let body = operation
                .pointer("/requestBody/content/application~1json/schema")
                .map(|schema| super::sample(spec, schema));
            calls.push((method.to_uppercase(), path.clone(), uri.clone(), body));
        }
    }
    calls
}

/// A person who is both an agent and a requester signs in to each separately: neither session
/// opens the other's API, under either cookie's name. Every call of the portal's but those open to
/// anyone needs a requester's session: an agent's, an add-on's token or no session at all is
/// refused. Every call of the agents' answers a requester's session as it answers no session. Both
/// walk the specification, so that a new route is checked here as soon as it is added.
#[sqlx::test]
async fn an_agent_s_session_never_opens_the_portal_nor_a_requester_s_the_agents_api(db: PgPool) {
    let (_, ada) = ada(&db).await;
    let agent = Client::new(&db).await;
    let addon = testing::addon(&db, "watchtower").await;
    let (portal_cookie, agent_cookie) =
        (crate::portal::SESSION_COOKIE, crate::auth::SESSION_COOKIE);
    let agent_token = token(&agent).to_owned();
    let ada_token = token(&ada).to_owned();
    let state = AppState::for_tests(&db);
    let anonymous = Client::anonymous(state.clone());
    let not_requesters = [
        ("no session", Client::anonymous(state.clone())),
        (
            "an agent's cookie",
            Client::with_cookie(state.clone(), &format!("{agent_cookie}={agent_token}")),
        ),
        (
            "an agent's token as the portal's cookie",
            Client::with_cookie(state.clone(), &format!("{portal_cookie}={agent_token}")),
        ),
        (
            "an add-on's token",
            Client::new_with_token(&db, &addon.token, agent.agent),
        ),
    ];
    let requesters = [
        Client::with_cookie(state.clone(), &format!("{portal_cookie}={ada_token}")),
        Client::with_cookie(state.clone(), &format!("{agent_cookie}={ada_token}")),
    ];

    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let (mut portal_calls, mut agents_calls) = (0, 0);
    for (method, path, uri, body) in every_call(&spec) {
        if path.starts_with("/api/portal/") {
            if OPEN_PORTAL_CALLS.contains(&(method.as_str(), path.as_str())) {
                continue;
            }
            for (who, client) in &not_requesters {
                assert_eq!(
                    client.call(&method, &uri, body.clone()).await,
                    signed_out(),
                    "{method} {uri} with {who}"
                );
            }
            portal_calls += 1;
        } else {
            let (expected, _) = anonymous.call(&method, &uri, body.clone()).await;
            for requester in &requesters {
                let (status, answer) = requester.call(&method, &uri, body.clone()).await;
                assert_eq!(
                    status, expected,
                    "{method} {uri} with {}: {answer}",
                    requester.cookie
                );
            }
            agents_calls += 1;
        }
    }
    assert!(
        // The session, its time left, the language, the tickets and a ticket.
        portal_calls >= 5,
        "only {portal_calls} portal calls checked"
    );
    assert!(
        agents_calls > 100,
        "only {agents_calls} agents' calls checked"
    );

    // Both still work, each on its own side.
    assert_eq!(
        agent.call("GET", "/api/session", None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await.0,
        StatusCode::OK
    );
}

/// Each request of the requester's starts the time without activity again; after 60 minutes
/// without any the session has ended.
#[sqlx::test]
async fn a_session_ends_after_an_hour_without_the_requester_s_activity(db: PgPool) {
    let (_, ada) = ada(&db).await;
    for _ in 0..3 {
        later(&ada.state, 59);
        ada.get("/api/portal/session").await;
    }
    later(&ada.state, 60);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// However active the requester, a session ends 10 hours after the sign-in.
#[sqlx::test]
async fn a_session_ends_ten_hours_after_the_sign_in(db: PgPool) {
    let (_, ada) = ada(&db).await;
    for _ in 0..10 {
        later(&ada.state, 59);
        ada.get("/api/portal/session").await;
    }
    later(&ada.state, 10);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// The portal's own refreshes say so, and do not keep the session open; they still need a live
/// one.
#[sqlx::test]
async fn the_portal_s_own_refreshes_are_no_activity(db: PgPool) {
    let (_, ada) = ada(&db).await;
    for _ in 0..5 {
        later(&ada.state, 10);
        for uri in ["/api/portal/session", "/api/portal/session/time-left"] {
            assert_eq!(refresh(&ada, uri).await.0, StatusCode::OK, "{uri}");
        }
    }
    later(&ada.state, 10);
    assert_eq!(refresh(&ada, "/api/portal/session").await, signed_out());
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// The core says how long the session has left before each limit, for the portal to warn;
/// asking without saying it is a refresh is activity, which is how the requester stays signed in.
#[sqlx::test]
async fn the_core_says_how_long_the_session_has_left(db: PgPool) {
    let (_, ada) = ada(&db).await;
    let uri = "/api/portal/session/time-left";
    assert_eq!(
        refresh(&ada, uri).await,
        (
            StatusCode::OK,
            json!({"inactivity_seconds": 3600, "maximum_seconds": 36000})
        )
    );
    later(&ada.state, 58);
    assert_eq!(
        refresh(&ada, uri).await.1,
        json!({"inactivity_seconds": 120, "maximum_seconds": 32520})
    );
    // Staying signed in.
    assert_eq!(
        ada.get(uri).await,
        json!({"inactivity_seconds": 3600, "maximum_seconds": 32520})
    );
}

/// The installation's limits are the agents': here 5 minutes without activity and 1 hour at most.
#[sqlx::test]
async fn the_installation_s_limits_apply(db: PgPool) {
    let (_, ada) = ada(&db).await;
    let ada = ada.in_state(AppState {
        session_limits: crate::auth::SessionLimits::new(5, 1)
            .unwrap()
            .with_clock(crate::clock::Clock::test()),
        ..AppState::for_tests(&db)
    });
    assert_eq!(
        refresh(&ada, "/api/portal/session/time-left").await.1,
        json!({"inactivity_seconds": 300, "maximum_seconds": 3600})
    );
    later(&ada.state, 5);
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}

/// Signing out ends the session, and takes the cookie off the path it was sent to; a session
/// opened with a link has nothing to end at an identity provider.
#[sqlx::test]
async fn signing_out_ends_the_session(db: PgPool) {
    let (_, ada) = ada(&db).await;
    let (status, headers, body) = ada
        .call_with_headers("DELETE", "/api/portal/session", None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({"identity_provider_sign_out": null}));
    let removal = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
    assert!(removal.starts_with("hd_portal_session=;"), "{removal}");
    assert!(removal.contains("Path=/api/portal"), "{removal}");
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    // Signing out again, or without a session, answers the same.
    assert_eq!(
        ada.call("DELETE", "/api/portal/session", None).await,
        (StatusCode::OK, json!({"identity_provider_sign_out": null}))
    );
}

/// Ended sessions are deleted; live ones stay.
#[sqlx::test]
async fn ended_sessions_are_deleted(db: PgPool) {
    let (_, ada) = ada(&db).await;
    later(&ada.state, 30);
    let brightfield: Uuid = sqlx::query_scalar("SELECT id FROM customers")
        .fetch_one(&db)
        .await
        .unwrap();
    testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let kim_token = crate::portal::open_session(
        &db,
        sqlx::query_scalar("SELECT requester_id FROM requester_addresses WHERE address = $1")
            .bind("kim@brightfield.test")
            .fetch_one(&db)
            .await
            .unwrap(),
        "kim@brightfield.test",
        ada.state.session_limits.now(),
    )
    .await
    .unwrap();
    let sessions = async || -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM requester_sessions")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    later(&ada.state, 30);
    crate::auth::forget_ended_sessions(&db, &ada.state.session_limits).await;
    assert_eq!(sessions().await, 1, "Ada's has ended, Kim's is live");
    let kim = Client::with_cookie(
        ada.state.clone(),
        &format!("{}={kim_token}", crate::portal::SESSION_COOKIE),
    );
    kim.get("/api/portal/session").await;
}

/// The requester chooses the portal's language, which it then speaks to them wherever they sign
/// in; only the languages it speaks are taken.
#[sqlx::test]
async fn the_requester_chooses_the_portal_s_language(db: PgPool) {
    let (_, ada) = ada(&db).await;
    let (status, _) = ada
        .call(
            "PUT",
            "/api/portal/language",
            Some(json!({"language": "it"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(ada.get("/api/portal/session").await["language"], "it");
    let elsewhere = Client::requester(&db, "ada@brightfield.test").await;
    assert_eq!(elsewhere.get("/api/portal/session").await["language"], "it");

    let (status, _) = ada
        .call(
            "PUT",
            "/api/portal/language",
            Some(json!({"language": "de"})),
        )
        .await;
    assert!(status.is_client_error(), "{status}");
    assert_eq!(ada.get("/api/portal/session").await["language"], "it");
}

/// A requester without a name is greeted by the address they signed in with: the portal has no
/// name for them.
#[sqlx::test]
async fn a_requester_without_a_name_has_none_in_the_portal(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let kim = Client::requester(&db, "kim@brightfield.test").await;
    assert_eq!(
        kim.get("/api/portal/session").await,
        json!({
            "name": null,
            "address": "kim@brightfield.test",
            "customer": "Brightfield",
            "language": "en",
        })
    );
}

/// Merging a requester signed in to the portal, with a link still to follow, merges them all the
/// same: their session and link go with them.
#[sqlx::test]
async fn a_requester_signed_in_can_be_merged(db: PgPool) {
    let (ada_id, ada) = ada(&db).await;
    let brightfield: Uuid = sqlx::query_scalar("SELECT id FROM customers")
        .fetch_one(&db)
        .await
        .unwrap();
    let kept = testing::requester(&db, brightfield, "a.fenwright@brightfield.test").await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    let (status, _) = portal
        .call(
            "POST",
            "/api/portal/sign-in-link",
            Some(json!({"address": "ada@brightfield.test", "language": "en"})),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    // The link is sent once the core has answered.
    portal.state.settle().await;

    let agent = Client::new(&db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{kept}/merge"),
            Some(json!({"requester_id": ada_id})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        ada.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
}
