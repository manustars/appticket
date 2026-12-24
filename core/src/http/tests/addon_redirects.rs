//! The core calls an add-on only at the URL it is registered at (sdk/README.md, "Registering"): no
//! call follows a redirect, whichever it is, and nothing reaches the address the redirect names.

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use sqlx::PgPool;

use super::Client;
use crate::addons::TICKET_OPENED;
use crate::testing;

/// The requests a server received: the method and the path of each.
type Received = Arc<Mutex<Vec<String>>>;

/// A server on a local port that answers every request as `answer` says for its path. Returns its
/// URL and what it received.
async fn server(
    answer: impl Fn(&Method, &str) -> Response + Clone + Send + Sync + 'static,
) -> (String, Received) {
    let received = Received::default();
    let app = Router::new().fallback({
        let received = received.clone();
        move |method: Method, uri: Uri| async move {
            let answered = answer(&method, uri.path());
            received
                .lock()
                .unwrap()
                .push(format!("{method} {}", uri.path()));
            answered
        }
    });
    (testing::serve(app).await, received)
}

/// An address with a secret in it, as a redirect may name.
const SECRET: &str = "ticket=s3cret";

/// A redirect to the same path under `target`.
fn redirect(status: StatusCode, target: &str, path: &str) -> Response {
    let to = format!("{target}{path}?{SECRET}");
    (status, [(axum::http::header::LOCATION, to)]).into_response()
}

fn taken(received: &Received) -> Vec<String> {
    std::mem::take(&mut received.lock().unwrap())
}

/// The add-on `watchtower` as those who manage add-ons read it.
async fn watchtower(api: &Client) -> Value {
    api.get("/api/admin/addons").await[0].clone()
}

/// An event delivery answered with a redirect has failed: Administration says that it is one and
/// what to do, without the address it names, and the event is retried as after any other failure,
/// until the add-on takes it at its own URL.
#[sqlx::test]
async fn an_event_answered_with_a_redirect_is_not_delivered_and_is_retried(db: PgPool) {
    let api = Client::new(&db).await;
    let (target, target_received) = server(|_, _| StatusCode::NO_CONTENT.into_response()).await;
    let answers = Arc::new(Mutex::new(StatusCode::MOVED_PERMANENTLY));
    let (url, received) = server({
        let answers = answers.clone();
        move |_, path| match *answers.lock().unwrap() {
            status if status.is_redirection() => redirect(status, &target, path),
            status => status.into_response(),
        }
    })
    .await;
    crate::addons::register(&db, "watchtower", &url, &[TICKET_OPENED.into()], &[])
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (status, body) = api
        .call(
            "POST",
            "/api/tickets",
            Some(json!({"customer_id": brightfield, "title": "Printer jams"})),
        )
        .await;
    assert!(status.is_success(), "{body}");

    let client = crate::addons::http_client().unwrap();
    let mut failed = 0;
    for (status, named) in [
        (StatusCode::MOVED_PERMANENTLY, "301 Moved Permanently"),
        (StatusCode::FOUND, "302 Found"),
        (StatusCode::SEE_OTHER, "303 See Other"),
        (StatusCode::TEMPORARY_REDIRECT, "307 Temporary Redirect"),
        (StatusCode::PERMANENT_REDIRECT, "308 Permanent Redirect"),
    ] {
        *answers.lock().unwrap() = status;
        assert_eq!(crate::addons::deliver_due(&db, &client).await.unwrap(), 0);
        assert_eq!(taken(&received), ["POST /events"]);
        let shown = watchtower(&api).await;
        assert_eq!(
            (&shown["pending"], &shown["failing"]),
            (&json!(1), &json!(1))
        );
        assert_eq!(
            shown["last_error"],
            format!(
                "the add-on's URL answers with a redirect ({named}), which the core does not \
                 follow: change the URL to the address the add-on itself answers at"
            )
        );
        failed += 1;
        // Not again before its delay.
        assert_eq!(crate::addons::deliver_due(&db, &client).await.unwrap(), 0);
        assert!(taken(&received).is_empty());
        let attempts: i32 = sqlx::query_scalar(
            "UPDATE event_deliveries SET next_attempt_at = now() RETURNING attempts",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(attempts, failed);
    }

    *answers.lock().unwrap() = StatusCode::NO_CONTENT;
    assert_eq!(crate::addons::deliver_due(&db, &client).await.unwrap(), 1);
    let shown = watchtower(&api).await;
    assert_eq!(
        (&shown["pending"], &shown["last_error"]),
        (&json!(0), &Value::Null)
    );
    assert!(taken(&target_received).is_empty());
}

/// Live details, asset states and the request for a link to remote access are not sent on either.
/// The add-on answers the read of live details that comes before the request for a link, so that
/// the request is made.
#[sqlx::test]
async fn no_read_nor_request_for_a_link_follows_a_redirect(db: PgPool) {
    let api = Client::new(&db).await;
    let details = json!({"state": "ok", "remote_access": {"views": ["desktop"], "online": true}});
    // What the target would answer is what the core asks for, so that following would show.
    let (target, target_received) = server({
        let details = details.clone();
        move |method, path| match (method, path) {
            (&Method::GET, "/assets") => {
                axum::Json(json!({"assets": [{"reference": "host-1", "state": "ok"}]}))
                    .into_response()
            }
            (&Method::GET, _) => axum::Json(details.clone()).into_response(),
            _ => {
                let ends_at = (time::OffsetDateTime::now_utc() + time::Duration::minutes(30))
                    .format(&time::format_description::well_known::Rfc3339)
                    .unwrap();
                axum::Json(
                    json!({"url": "https://mesh.example.com/share", "id": "share-1",
                                  "ends_at": ends_at}),
                )
                .into_response()
            }
        }
    })
    .await;
    let (url, received) = server(move |method, path| match (method, path) {
        (&Method::GET, "/assets/host-2") => axum::Json(details.clone()).into_response(),
        _ => redirect(StatusCode::TEMPORARY_REDIRECT, &target, path),
    })
    .await;
    testing::addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = testing::supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    let pc = testing::supplied_asset(&db, brightfield, "PC-0042", "watchtower", "host-2").await;

    let live = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(live[0]["addon"], "watchtower");
    assert_eq!(live[0]["details"], Value::Null, "{live}");
    assert_eq!(taken(&received), ["GET /assets/host-1"]);

    let listed = api.get("/api/assets").await;
    // The asset the target would give a state to.
    let server = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "SRV-01")
        .unwrap_or_else(|| panic!("no SRV-01 in {listed}"));
    assert_eq!(server["state"], Value::Null, "{listed}");
    assert_eq!(taken(&received), ["GET /assets"]);

    let (status, body) = api
        .call(
            "POST",
            &format!("/api/assets/{pc}/remote-sessions"),
            Some(json!({"addon": "watchtower", "view": "desktop"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["error"],
        "The add-on watchtower could not open remote access to PC-0042: the core's log says why."
    );
    assert_eq!(
        taken(&received),
        ["GET /assets/host-2", "POST /assets/host-2/remote-access"]
    );
    assert!(taken(&target_received).is_empty());
}
