//! The agents' UI and the requesters' portal, built by `npm run build` into `web/dist`, served next
//! to the API when `HD_WEB_DIR` points at it. Both route with `#`, so the server only needs their
//! files, with `portal/index.html` for any other path under `/portal/` (`/portal` itself is sent
//! there) and `index.html` for any other path.

use std::convert::Infallible;
use std::path::{Path, PathBuf};

use axum::{
    Router,
    body::Body,
    extract::Request,
    http::{HeaderValue, header},
    response::{IntoResponse, Redirect, Response},
};
use tower::{Service, ServiceExt, service_fn};
use tower_http::services::{ServeDir, ServeFile};

use super::ApiError;
use super::browser_headers::Page;

/// Build assets carry a content hash in their name: they never change under the same name.
const LONG_CACHE: &str = "public, max-age=31536000, immutable";
/// Everything else, `index.html` first, is checked again on every load.
const NO_CACHE: &str = "no-cache";

fn with_cache(response: Response, value: &'static str) -> Response {
    let mut response = response;
    if response.status().is_success() {
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    }
    response
}

/// To the portal's page, with what was asked of it.
fn to_portal(query: Option<&str>) -> Response {
    let query = query.map(|query| format!("?{query}")).unwrap_or_default();
    Redirect::temporary(&format!("/portal/{query}")).into_response()
}

/// `file`, one of the two pages, for any path, with its mark for the headers it gets.
fn page(
    file: PathBuf,
) -> impl Service<Request, Response = Response, Error = Infallible, Future: Send> + Clone {
    let file = ServeFile::new(file);
    service_fn(move |request: Request| {
        let file = file.clone();
        async move {
            let mut response = file.oneshot(request).await?.map(Body::new);
            response.extensions_mut().insert(Page);
            Ok(response)
        }
    })
}

/// `api` plus the UI built into `dir`: hashed files under `/assets/` (404 when missing), other
/// files of `dir`, `portal/index.html` for any other path under `/portal/`, and `index.html` for
/// any other path. Unknown `/api` paths stay JSON errors.
pub fn with_web(api: Router, dir: &Path) -> Router {
    let hashed = ServeDir::new(dir.join("assets"));
    let assets = service_fn(move |request: Request| {
        let hashed = hashed.clone();
        async move {
            let response = hashed.oneshot(request).await?;
            Ok::<_, Infallible>(with_cache(response.map(Body::new), LONG_CACHE))
        }
    });
    let ui = page(dir.join("index.html"));
    let portal = page(dir.join("portal/index.html"));
    // A folder of `dir` has no page of its own but the two above.
    let files = ServeDir::new(dir).append_index_html_on_directories(false);
    let ui_files = files.clone().fallback(ui.clone());
    let portal_files = files.fallback(portal.clone());
    let fallback = service_fn(move |request: Request| {
        let (ui, portal) = (ui.clone(), portal.clone());
        let (ui_files, portal_files) = (ui_files.clone(), portal_files.clone());
        async move {
            let path = request.uri().path();
            if path == "/api" || path.starts_with("/api/") {
                return Ok::<_, Infallible>(ApiError::NotFound("API route").into_response());
            }
            let response = match path {
                "/portal" => return Ok(to_portal(request.uri().query())),
                // The pages by their files' names, which are pages all the same.
                "/index.html" => ui.oneshot(request).await?,
                "/portal/index.html" => portal.oneshot(request).await?,
                _ if path.starts_with("/portal/") => {
                    portal_files.oneshot(request).await?.map(Body::new)
                }
                _ => ui_files.oneshot(request).await?.map(Body::new),
            };
            Ok(with_cache(response, NO_CACHE))
        }
    });
    api.nest_service("/assets", assets)
        .fallback_service(fallback)
}

#[cfg(test)]
pub(in crate::http) mod tests {
    use super::*;
    use crate::http::{AppState, FrameAncestors, app};
    use axum::http::StatusCode;
    use http_body_util::BodyExt;
    use sqlx::PgPool;

    /// A built UI in a fresh directory: the two pages, one hashed asset, the script both pages
    /// run first and a font's licence.
    pub(in crate::http) fn built_ui() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("hd-web-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(
            dir.join("index.html"),
            "<!doctype html><title>Help desk</title>",
        )
        .unwrap();
        std::fs::write(dir.join("assets/index-3f2a9c.js"), "console.log('ui')").unwrap();
        std::fs::create_dir_all(dir.join("portal")).unwrap();
        std::fs::write(
            dir.join("portal/index.html"),
            "<!doctype html><title>Portal</title>",
        )
        .unwrap();
        std::fs::write(dir.join("theme.js"), "// the theme").unwrap();
        std::fs::create_dir_all(dir.join("font-licences")).unwrap();
        std::fs::write(dir.join("font-licences/example.txt"), "the licence").unwrap();
        dir
    }

    async fn get(app: &Router, path: &str) -> (StatusCode, Option<String>, String) {
        let response = app
            .clone()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let cache = response
            .headers()
            .get(header::CACHE_CONTROL)
            .map(|v| v.to_str().unwrap().to_owned());
        let body = response.into_body().collect().await.unwrap().to_bytes();
        (status, cache, String::from_utf8_lossy(&body).into_owned())
    }

    #[sqlx::test]
    async fn the_ui_is_served_next_to_the_api(db: PgPool) {
        let dir = built_ui();
        let state = AppState {
            sender: None,
            ..AppState::for_tests(&db)
        };
        let app = app(state, Some(&dir), &FrameAncestors::default());

        let (status, cache, body) = get(&app, "/").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some(NO_CACHE));
        assert!(body.contains("<title>Help desk</title>"));

        let (status, cache, body) = get(&app, "/assets/index-3f2a9c.js").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some(LONG_CACHE));
        assert_eq!(body, "console.log('ui')");

        // The script both pages run before the first paint keeps its name from one version to the
        // next, so the browser asks for it again, as for the pages.
        let (status, cache, body) = get(&app, "/theme.js").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some(NO_CACHE));
        assert_eq!(body, "// the theme");

        // A path the UI does not have still opens the UI.
        let (status, cache, body) = get(&app, "/tickets/12").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(cache.as_deref(), Some(NO_CACHE));
        assert!(body.contains("<title>Help desk</title>"));

        // The portal, at its own path, with any path under it, opens the portal; a path that only
        // begins the same does not.
        let response = app
            .clone()
            .oneshot(Request::get("/portal").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert!(response.status().is_redirection());
        assert_eq!(response.headers()[header::LOCATION], "/portal/");
        for path in ["/portal/", "/portal/sign-in/whatever"] {
            let (status, cache, body) = get(&app, path).await;
            assert_eq!(status, StatusCode::OK, "{path}");
            assert_eq!(cache.as_deref(), Some(NO_CACHE), "{path}");
            assert!(body.contains("<title>Portal</title>"), "{path}: {body}");
        }
        let (_, _, body) = get(&app, "/portals").await;
        assert!(body.contains("<title>Help desk</title>"), "{body}");

        // A missing asset is missing, and nothing marks the 404 as cacheable forever.
        let (status, cache, _) = get(&app, "/assets/index-000000.js").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(cache, None);

        // The API keeps answering for itself, unknown paths included.
        let (status, _, body) = get(&app, "/api/health").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("\"status\""));
        let (status, _, body) = get(&app, "/api/no-such-thing").await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, r#"{"error":"API route not found."}"#);
        let (status, _, _) = get(&app, "/api/openapi.json").await;
        assert_eq!(status, StatusCode::OK);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
