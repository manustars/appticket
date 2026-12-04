//! Remote access through the real router (docs/domain-rules.md, "Add-ons"; ADR 0014), against a
//! stub add-on that offers it in its live details and answers the core's requests for a link.

use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Client;
use crate::testing::{self, Answer, addon_at, fake_addon_routes, serve, supplied_asset};

/// What the stub add-on answers a request for a link.
#[derive(Clone)]
enum LinkAnswer {
    /// 200 with a link to `https://mesh.example.com/sharing?c=link-of-<id>` that ends at
    /// `ends_at`, the add-on knowing it as `id`.
    Opened {
        id: &'static str,
        ends_at: OffsetDateTime,
    },
}

/// The requests for a link the stub received: the reference, the headers and the raw body.
type LinkRequests = Arc<Mutex<Vec<(String, HeaderMap, Bytes)>>>;

/// A stub add-on that answers reads of live details as `details` says for the reference, and
/// requests for a link as `link` says for it.
async fn stub(
    details: impl Fn(&str) -> Answer + Clone + Send + Sync + 'static,
    link: impl Fn(&str) -> LinkAnswer + Clone + Send + Sync + 'static,
) -> (String, LinkRequests) {
    use axum::response::IntoResponse;
    let (reads, _) = fake_addon_routes(details);
    let requests = LinkRequests::default();
    let links = axum::Router::new().route(
        "/assets/{reference}/remote-access",
        axum::routing::post({
            let requests = requests.clone();
            move |axum::extract::Path(reference): axum::extract::Path<String>,
                  headers: HeaderMap,
                  body: Bytes| async move {
                requests
                    .lock()
                    .unwrap()
                    .push((reference.clone(), headers, body));
                match link(&reference) {
                    LinkAnswer::Opened { id, ends_at } => axum::Json(json!({
                        "url": format!("https://mesh.example.com/sharing?c=link-of-{id}"),
                        "ends_at": ends_at.format(&Rfc3339).unwrap(),
                        "id": id,
                    }))
                    .into_response(),
                }
            }
        }),
    );
    (serve(reads.merge(links)).await, requests)
}

/// Live details that offer `views`, the device reachable now or not.
fn offering(views: &[&str], online: bool) -> Value {
    json!({"state": "ok", "remote_access": {"views": views, "online": online}})
}

/// An hour from now, to the second, as a link's end.
fn in_an_hour() -> OffsetDateTime {
    (OffsetDateTime::now_utc() + time::Duration::hours(1))
        .replace_nanosecond(0)
        .unwrap()
}

/// An agent whose role controls assets remotely opens a view of an asset: the core asks the add-on
/// that offers it for a link, signed with the add-on's event secret, with the reference it knows
/// the asset by, the view and the agent's name, and answers the link and its end, which no cache
/// keeps.
#[sqlx::test]
async fn an_agent_opens_a_view_of_an_asset_through_the_addon_that_offers_it(db: PgPool) {
    let api = Client::new(&db).await;
    let ends_at = in_an_hour();
    let (url, requests) = stub(
        |_| Answer::Json(offering(&["desktop", "terminal", "files"], true)),
        move |_| LinkAnswer::Opened {
            id: "share-1",
            ends_at,
        },
    )
    .await;
    let meshcentral = addon_at(&db, "meshcentral", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "node//pc 42").await;

    let (status, headers, body) = api
        .call_with_headers(
            "POST",
            &format!("/api/assets/{pc}/remote-sessions"),
            Some(json!({"addon": "meshcentral", "view": "terminal"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        body,
        json!({"url": "https://mesh.example.com/sharing?c=link-of-share-1",
               "ends_at": ends_at.format(&Rfc3339).unwrap()})
    );
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 1);
    let (reference, headers, raw) = &requests[0];
    assert_eq!(reference, "node//pc 42", "one path segment, decoded");
    assert_eq!(
        serde_json::from_slice::<Value>(raw).unwrap(),
        json!({"view": "terminal", "agent_name": "marco"})
    );
    let timestamp: u64 = headers[crate::addons::HEADER_TIMESTAMP]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let mut signed = b"POST /assets/node//pc 42/remote-access\n".to_vec();
    signed.extend_from_slice(raw);
    assert_eq!(
        headers[crate::addons::HEADER_SIGNATURE].to_str().unwrap(),
        crate::addons::signature(&meshcentral.event_secret, timestamp, &signed)
    );
}
