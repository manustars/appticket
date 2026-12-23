//! What takes one of the places an address has for sign-ins through an identity provider under
//! way (docs/deploy.md): a browser navigating to where sign-ins set out, once however often it
//! starts again. The same on both sides, the agents' and the portal's.

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;

use super::portal_identity_provider::{unreachable_issuer, with_provider};
use super::{Logs, connection_from};
use crate::http::identity_provider::tests::{provider_offering, state_with_issuer};
use crate::http::{AppState, router};
use crate::oidc::{AGENTS, REQUESTERS, Side};

/// How many sign-ins an address may have under way on a side, as docs/deploy.md says.
const PLACES: usize = 20;

const OFFICE: &str = "192.0.2.7";
const ELSEWHERE: &str = "198.51.100.4";

/// What a browser sends with a person's navigation.
const NAVIGATION: &[(&str, &[u8])] = &[
    ("sec-fetch-dest", b"document"),
    ("sec-fetch-mode", b"navigate"),
];

/// The core with a provider on each side, both on this machine: it has a sign-in page to send
/// browsers to, and exchanges no code.
async fn both_sides(db: &PgPool) -> AppState {
    both_sides_at(db, &provider_offering(None).await)
}

/// The core with the provider at `issuer` on each side.
fn both_sides_at(db: &PgPool, issuer: &str) -> AppState {
    with_provider(state_with_issuer(db, issuer), issuer)
}

/// What signing in through the agents' provider last did wrong, as Administration shows it.
async fn last_error(admin: &super::Client) -> Value {
    let seen = admin.get("/api/admin/identity-provider").await;
    seen["openid_connect"]["activity"]["last_error"].clone()
}

/// What the core answered a browser.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Value,
}

impl Answer {
    fn location(&self) -> &str {
        self.headers[header::LOCATION].to_str().unwrap()
    }

    /// The sign-in the browser was sent to the provider with: its state cookie, as `name=value`,
    /// and the callback's address the provider sends it back to.
    fn set_out(&self, side: Side) -> UnderWay {
        assert_eq!(self.status, StatusCode::SEE_OTHER, "{}", self.body);
        let to = url::Url::parse(self.location()).expect("the provider's page");
        let state = to
            .query_pairs()
            .find(|(name, _)| name == "state")
            .expect("a state")
            .1
            .into_owned();
        let cookie = format!("{}={state}", side.state_cookie);
        assert!(
            self.headers
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|line| line.to_str().unwrap().starts_with(&format!("{cookie};"))),
            "{:?}",
            self.headers
        );
        UnderWay {
            cookie,
            back: format!("{}?code=c&state={state}", side.callback_path),
        }
    }
}

/// A sign-in under way, as the browser that set out keeps it.
struct UnderWay {
    cookie: String,
    back: String,
}

/// A browser at `from` asks for `uri`, with the headers `sent` and maybe a cookie.
async fn ask(
    state: &AppState,
    uri: &str,
    from: &str,
    sent: &[(&str, &[u8])],
    cookie: Option<&str>,
) -> Answer {
    let mut request = Request::builder().uri(uri).extension(connection_from(from));
    for (name, value) in sent {
        request = request.header(*name, HeaderValue::from_bytes(value).unwrap());
    }
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let (parts, body) = response.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: serde_json::from_slice(&bytes).unwrap_or_default(),
    }
}

/// A person at `from` opens the sign-in, in a browser that has none under way or keeps `cookie`.
async fn navigate(state: &AppState, side: Side, from: &str, cookie: Option<&str>) -> Answer {
    ask(state, side.begin_path, from, NAVIGATION, cookie).await
}

/// `count` browsers at `from` set out.
async fn browsers_set_out(state: &AppState, side: Side, from: &str, count: usize) -> Vec<UnderWay> {
    let mut under_way = Vec::new();
    for _ in 0..count {
        under_way.push(navigate(state, side, from, None).await.set_out(side));
    }
    under_way
}

/// The provider sends a browser back with a sign-in, and the browser brings `cookie`: what the
/// core logs of it. It always fails here, since this provider exchanges no code; the log tells a
/// sign-in the core took to the provider from one it did not know.
async fn come_back(state: &AppState, side: Side, back: &str, cookie: &str) -> String {
    let logs = Logs::default();
    let _capturing = logs.capture();
    let answer = ask(state, back, OFFICE, NAVIGATION, Some(cookie)).await;
    assert_eq!(answer.status, StatusCode::SEE_OTHER);
    assert_eq!(
        answer.location(),
        format!("{}?sign_in_error=failed", side.sign_in_page)
    );
    logs.text()
}

const UNKNOWN: &str = "the sign-in is unknown, used or expired";
const TAKEN_TO_THE_PROVIDER: &str = "exchanging the code at the identity provider";

/// Requests a browser marks as anything but a person's navigation are refused: they set no
/// cookie and take no place.
#[sqlx::test]
async fn only_a_navigation_starts_a_sign_in_through_the_provider(db: PgPool) {
    let state = both_sides(&db).await;
    let marked: &[&[(&str, &[u8])]] = &[
        // An image, a script, a frame, a fetch in the page and one to another site.
        &[("sec-fetch-dest", b"image"), ("sec-fetch-mode", b"no-cors")],
        &[
            ("sec-fetch-dest", b"script"),
            ("sec-fetch-mode", b"no-cors"),
        ],
        &[
            ("sec-fetch-dest", b"iframe"),
            ("sec-fetch-mode", b"navigate"),
        ],
        &[("sec-fetch-dest", b"empty"), ("sec-fetch-mode", b"cors")],
        &[("sec-fetch-dest", b"empty"), ("sec-fetch-mode", b"no-cors")],
        // Either header is enough.
        &[("sec-fetch-dest", b"image")],
        &[("sec-fetch-mode", b"cors")],
        &[("sec-fetch-dest", b"document"), ("sec-fetch-mode", b"cors")],
        // Whatever else they say: twice, or no text.
        &[
            ("sec-fetch-dest", b"document"),
            ("sec-fetch-dest", b"image"),
        ],
        &[("sec-fetch-mode", b"navigate\xff")],
    ];
    for side in [AGENTS, REQUESTERS] {
        browsers_set_out(&state, side, OFFICE, PLACES - 2).await;
        for sent in marked {
            let refused = ask(&state, side.begin_path, OFFICE, sent, None).await;
            assert_eq!(
                refused.status,
                StatusCode::FORBIDDEN,
                "{} {sent:?}",
                side.name
            );
            assert_eq!(
                refused.body["error"],
                "Signing in through the identity provider starts only by opening its page in the \
                 browser."
            );
            assert!(!refused.headers.contains_key(header::SET_COOKIE));
            assert!(!refused.headers.contains_key(header::LOCATION));
        }
        // The two places left are still there: for a navigation, and for a client that sends
        // neither header.
        navigate(&state, side, OFFICE, None).await.set_out(side);
        ask(&state, side.begin_path, OFFICE, &[], None)
            .await
            .set_out(side);
        let full = navigate(&state, side, OFFICE, None).await;
        assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS, "{}", side.name);
    }
}

/// A refused request does not ask the provider: one that cannot be reached does not show as
/// failing until a navigation asks it.
#[sqlx::test]
async fn a_request_that_is_no_navigation_does_not_ask_the_provider(db: PgPool) {
    let state = both_sides_at(&db, &unreachable_issuer());
    let image: &[(&str, &[u8])] = &[("sec-fetch-dest", b"image"), ("sec-fetch-mode", b"no-cors")];
    for side in [AGENTS, REQUESTERS] {
        let refused = ask(&state, side.begin_path, OFFICE, image, None).await;
        assert_eq!(refused.status, StatusCode::FORBIDDEN, "{}", side.name);
    }
    let admin = super::Client::new(&db).await.in_state(state.clone());
    assert_eq!(last_error(&admin).await, Value::Null);
    navigate(&state, AGENTS, OFFICE, None).await;
    assert!(last_error(&admin).await.is_string());
}

/// A browser that starts again takes the place it had, also when its address has no other.
#[sqlx::test]
async fn a_browser_that_starts_again_takes_the_place_it_had(db: PgPool) {
    let state = both_sides(&db).await;
    for side in [AGENTS, REQUESTERS] {
        let mut browsers = browsers_set_out(&state, side, OFFICE, PLACES).await;
        let left = browsers.pop().unwrap();
        navigate(&state, side, OFFICE, Some(&left.cookie))
            .await
            .set_out(side);
        let other = navigate(&state, side, OFFICE, None).await;
        assert_eq!(other.status, StatusCode::TOO_MANY_REQUESTS, "{}", side.name);
    }
}

/// The sign-in a browser replaced is unknown from then on, even to a browser that still keeps its
/// state; the one that replaced it goes on.
#[sqlx::test]
async fn a_replaced_sign_in_does_not_come_back(db: PgPool) {
    let state = both_sides(&db).await;
    for side in [AGENTS, REQUESTERS] {
        let left = navigate(&state, side, OFFICE, None).await.set_out(side);
        let again = navigate(&state, side, OFFICE, Some(&left.cookie))
            .await
            .set_out(side);
        assert_ne!(again.cookie, left.cookie);
        let log = come_back(&state, side, &left.back, &left.cookie).await;
        assert!(log.contains(UNKNOWN), "{}: {log}", side.name);
        let log = come_back(&state, side, &again.back, &again.cookie).await;
        assert!(log.contains(TAKEN_TO_THE_PROVIDER), "{}: {log}", side.name);
    }
}

/// A browser that starts again from another address leaves the place it had at the first one;
/// when the other address has none left, it is refused and keeps the sign-in it had.
#[sqlx::test]
async fn a_browser_that_changed_address_replaces_its_sign_in_too(db: PgPool) {
    let state = both_sides(&db).await;
    for side in [AGENTS, REQUESTERS] {
        let mut browsers = browsers_set_out(&state, side, OFFICE, PLACES).await;
        let moving = browsers.pop().unwrap();
        let kept = browsers.pop().unwrap();
        browsers_set_out(&state, side, ELSEWHERE, PLACES - 1).await;

        navigate(&state, side, ELSEWHERE, Some(&moving.cookie))
            .await
            .set_out(side);
        navigate(&state, side, OFFICE, None).await.set_out(side);
        let full = navigate(&state, side, OFFICE, None).await;
        assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS, "{}", side.name);

        let refused = navigate(&state, side, ELSEWHERE, Some(&kept.cookie)).await;
        assert_eq!(refused.status, StatusCode::TOO_MANY_REQUESTS);
        assert!(!refused.headers.contains_key(header::SET_COOKIE));
        let log = come_back(&state, side, &kept.back, &kept.cookie).await;
        assert!(log.contains(TAKEN_TO_THE_PROVIDER), "{}: {log}", side.name);
    }
}

/// A browser that starts again while the provider cannot be reached goes back to the sign-in page:
/// neither the sign-in it had nor the new one keeps a place.
#[sqlx::test]
async fn starting_again_with_the_provider_unreachable_leaves_no_place_taken(db: PgPool) {
    let state = both_sides(&db).await;
    let unreachable = both_sides_at(&db, &unreachable_issuer());
    for side in [AGENTS, REQUESTERS] {
        let mut browsers = browsers_set_out(&state, side, OFFICE, PLACES).await;
        let left = browsers.pop().unwrap();
        let failed = navigate(&unreachable, side, OFFICE, Some(&left.cookie)).await;
        assert_eq!(failed.status, StatusCode::SEE_OTHER, "{}", failed.body);
        assert_eq!(
            failed.location(),
            format!("{}?sign_in_error=failed", side.sign_in_page)
        );
        navigate(&state, side, OFFICE, None).await.set_out(side);
        let full = navigate(&state, side, OFFICE, None).await;
        assert_eq!(full.status, StatusCode::TOO_MANY_REQUESTS, "{}", side.name);
    }
}
