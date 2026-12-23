//! What every answer of the core tells the browser it may do (docs/deploy.md, "Headers for the
//! browser"): pages, files, the API, errors and redirects.

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use sqlx::PgPool;
use tower::ServiceExt;

use super::connection_from;
use crate::http::identity_provider::tests::{provider_offering, state_with_issuer};
use crate::http::web::tests::built_ui;
use crate::http::{AppState, FrameAncestors, app, parse_frame_ancestors};
use crate::oidc::AGENTS;

/// The policy of a page, but for who may show it in a frame.
const PAGE: &str = "default-src 'none'; script-src 'self'; style-src 'self'; font-src 'self'; \
     img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors ";

const NOTHING_RUNS: &str = "default-src 'none'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'; sandbox";

async fn ask(app: &Router, request: axum::http::request::Builder) -> (StatusCode, HeaderMap) {
    let request = request.extension(connection_from("192.0.2.1"));
    let response = app
        .clone()
        .oneshot(request.body(Body::empty()).unwrap())
        .await
        .unwrap();
    (response.status(), response.headers().clone())
}

/// The one value of the header `name`; `None` without the header.
fn only<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next().map(|v| v.to_str().unwrap());
    assert!(values.next().is_none(), "{name} twice: {headers:?}");
    value
}

/// Checks the headers every answer carries, whatever its policy, and returns its policy.
fn policy<'a>(what: &str, headers: &'a HeaderMap) -> &'a str {
    assert_eq!(
        only(headers, "x-content-type-options"),
        Some("nosniff"),
        "{what}"
    );
    assert_eq!(
        only(headers, "referrer-policy"),
        Some("same-origin"),
        "{what}"
    );
    // Left to whatever ends TLS in front of the core.
    assert_eq!(only(headers, "strict-transport-security"), None, "{what}");
    only(headers, "content-security-policy").unwrap_or_else(|| panic!("{what}: no policy"))
}

/// Checks that `request` is answered `status` and that nothing runs in the answer, which no site
/// shows in a frame.
async fn nothing_runs(app: &Router, method: &str, path: &str, status: StatusCode) {
    let what = format!("{method} {path}");
    let (answered, headers) = ask(app, Request::builder().method(method).uri(path)).await;
    assert_eq!(answered, status, "{what}");
    assert_eq!(policy(&what, &headers), NOTHING_RUNS, "{what}");
    assert_eq!(only(&headers, "x-frame-options"), Some("DENY"), "{what}");
}

/// The answers that are no page, the same whether sites may show the pages in a frame or not.
async fn answers_that_are_no_page(app: &Router) {
    for (method, path, status) in [
        // The files of the build that are no page.
        ("GET", "/assets/index-3f2a9c.js", StatusCode::OK),
        ("GET", "/theme.js", StatusCode::OK),
        ("GET", "/font-licences/example.txt", StatusCode::OK),
        ("GET", "/assets/index-000000.js", StatusCode::NOT_FOUND),
        ("POST", "/theme.js", StatusCode::METHOD_NOT_ALLOWED),
        // To the portal.
        ("GET", "/portal", StatusCode::TEMPORARY_REDIRECT),
        // The API: an answer, its specification, and its refusals.
        ("GET", "/api/health", StatusCode::OK),
        ("GET", "/api/openapi.json", StatusCode::OK),
        ("GET", "/api/tickets", StatusCode::UNAUTHORIZED),
        ("GET", "/api/portal/tickets", StatusCode::UNAUTHORIZED),
        ("GET", "/api/no-such-thing", StatusCode::NOT_FOUND),
        ("DELETE", "/api/health", StatusCode::METHOD_NOT_ALLOWED),
        // Refused before it reaches the handler: no JSON.
        ("POST", "/api/session", StatusCode::UNSUPPORTED_MEDIA_TYPE),
    ] {
        nothing_runs(app, method, path, status).await;
    }
}

/// Checks the policy and the X-Frame-Options of the page at `path`, both when it is given and when
/// the browser asks again and it has not changed: the browser puts the headers of that answer in
/// place of those it kept with the page, so they are the page's.
async fn is_a_page(app: &Router, path: &str, ancestors: &str, x_frame_options: Option<&str>) {
    let (status, given) = ask(app, Request::get(path)).await;
    assert_eq!(status, StatusCode::OK, "{path}");
    let again = Request::get(path).header(
        header::IF_MODIFIED_SINCE,
        given.get(header::LAST_MODIFIED).unwrap(),
    );
    let (status, unchanged) = ask(app, again).await;
    assert_eq!(status, StatusCode::NOT_MODIFIED, "{path}");
    for headers in [given, unchanged] {
        assert_eq!(
            policy(path, &headers),
            format!("{PAGE}{ancestors}"),
            "{path}"
        );
        assert_eq!(only(&headers, "x-frame-options"), x_frame_options, "{path}");
    }
}

/// Every address that opens a page: the agents' UI and the portal, by any path of theirs.
const PAGES: [&str; 6] = [
    "/",
    "/index.html",
    "/tickets/12",
    "/portal/",
    "/portal/index.html",
    "/portal/sign-in/whatever",
];

#[sqlx::test]
async fn every_answer_says_what_the_browser_may_do(db: PgPool) {
    let dir = built_ui();
    let core = app(
        AppState::for_tests(&db),
        Some(&dir),
        &FrameAncestors::default(),
    );

    for path in PAGES {
        is_a_page(&core, path, "'none'", Some("DENY")).await;
    }
    answers_that_are_no_page(&core).await;

    // An answer to a failure of the core's own.
    db.close().await;
    nothing_runs(
        &core,
        "GET",
        "/api/session/options",
        StatusCode::INTERNAL_SERVER_ERROR,
    )
    .await;

    std::fs::remove_dir_all(dir).unwrap();
}

/// The sites named may show the pages, and only the pages. X-Frame-Options, which cannot name a
/// site, is then not sent with them.
#[sqlx::test]
async fn the_sites_named_may_show_the_pages_in_a_frame(db: PgPool) {
    let dir = built_ui();
    let sites =
        parse_frame_ancestors("https://Intranet.example.com, http://192.0.2.10:8080").unwrap();
    let core = app(AppState::for_tests(&db), Some(&dir), &sites);

    for path in PAGES {
        let ancestors = "https://intranet.example.com http://192.0.2.10:8080";
        is_a_page(&core, path, ancestors, None).await;
    }
    answers_that_are_no_page(&core).await;

    std::fs::remove_dir_all(dir).unwrap();
}

/// A redirect to the identity provider keeps the cookie it sets.
#[sqlx::test]
async fn the_redirect_to_the_identity_provider_says_it_too(db: PgPool) {
    let state = state_with_issuer(&db, &provider_offering(None).await);
    let core = app(state, None, &FrameAncestors::default());
    let (status, headers) = ask(&core, Request::get(AGENTS.begin_path)).await;
    assert_eq!(status, StatusCode::SEE_OTHER);
    assert_eq!(policy(AGENTS.begin_path, &headers), NOTHING_RUNS);
    let cookie = only(&headers, "set-cookie").unwrap();
    assert!(cookie.starts_with(AGENTS.state_cookie), "{cookie}");
}

/// Without the UI, as in development, the core's answers carry them too.
#[sqlx::test]
async fn the_api_alone_says_it_too(db: PgPool) {
    let core = app(AppState::for_tests(&db), None, &FrameAncestors::default());
    nothing_runs(&core, "GET", "/api/health", StatusCode::OK).await;
    nothing_runs(&core, "GET", "/", StatusCode::NOT_FOUND).await;
}
