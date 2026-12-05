//! The live details of assets, as agents read them beside a customer's assets and a ticket's.

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing::{
    self, Answer, addon_at, fake_addon, link_addon, live_details_answer, supplied_asset,
};

/// Beside a customer's assets agents read the live details of each from its source, with every
/// label in each language the add-on gave; a hand-made asset has none.
#[sqlx::test]
async fn agents_read_the_live_details_of_a_customer_s_assets(db: PgPool) {
    let api = Client::new(&db).await;
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset(&db, brightfield, "Laptop", "PC-0001").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;

    let details = api
        .get(&format!("/api/customers/{brightfield}/assets/live-details"))
        .await;
    assert_eq!(
        details,
        json!([{
            "asset_id": srv,
            "addon": "watchtower",
            "details": {
                "state": "warning",
                "fields": [
                    {"label": {"en": "Disk /var", "it": "Disco /var"}, "value": "91% full"},
                    {"label": {"en": "Uptime"}, "value": "12 days"}
                ],
                "links": [{"label": {"en": "Open in Watchtower"},
                           "url": "https://watchtower.example.com/hosts/1042"}]
            }
        }])
    );

    let (status, _) = api
        .call(
            "GET",
            &format!(
                "/api/customers/{}/assets/live-details",
                uuid::Uuid::new_v4()
            ),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "a customer that does not exist"
    );
}

/// On a ticket agents read the live details of the ticket's assets only. One add-on that answers
/// late leaves the others' details as they are and the page's request within time; a ticket that
/// does not exist is not found.
#[sqlx::test]
async fn a_ticket_s_assets_have_their_live_details_and_a_slow_addon_holds_nothing_up(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    let pc = supplied_asset(&db, brightfield, "PC-0042", "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let number = testing::ticket(&db, brightfield, None, "<disk@brightfield.test>").await;
    for asset in [srv, pc] {
        let (status, body) = api
            .call(
                "PUT",
                &format!("/api/tickets/{number}/assets/{asset}"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    }

    let started = Instant::now();
    let details = api
        .get(&format!("/api/tickets/{number}/assets/live-details"))
        .await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    // In the order the ticket lists its assets: by kind, then name.
    assert_eq!(
        got,
        [
            (pc.to_string(), "inventory".to_owned(), false),
            (srv.to_string(), "watchtower".to_owned(), true),
        ]
    );
    // Each add-on was asked with its own reference, and only for the assets the ticket links.
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked
            .lock()
            .unwrap()
            .iter()
            .map(|(r, _)| r.clone())
            .collect()
    };
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let (status, _) = api
        .call("GET", "/api/tickets/999999/assets/live-details", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// On an asset's page agents read the live details of that asset alone: from its source, then the
/// add-ons linked to it, one that does not answer in time unavailable, and no other asset's add-on
/// asked. An asset of a customer outside the agent's access is not found before any add-on is
/// asked, as one that does not exist; a retired asset's add-ons are not asked, and it has none.
#[sqlx::test]
async fn an_asset_s_page_reads_the_live_details_of_that_asset_alone(db: PgPool) {
    let api = Client::new(&db).await;
    let (fast, fast_asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &fast).await;
    let (slow, slow_asked) =
        fake_addon(|_| Answer::Late(Duration::from_secs(5), live_details_answer())).await;
    addon_at(&db, "inventory", &slow).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1042").await;
    link_addon(&db, srv, "inventory", "pc-42").await;
    supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-1043").await;
    let depot = supplied_asset(&db, oakmont, "SRV-OM", "watchtower", "host-om").await;
    let references = |asked: &testing::Asked| -> Vec<String> {
        asked.lock().unwrap().drain(..).map(|(r, _)| r).collect()
    };

    let started = Instant::now();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(4), "took {took:?}");
    let got: Vec<(String, String, bool)> = details
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["asset_id"].as_str().unwrap().to_owned(),
                d["addon"].as_str().unwrap().to_owned(),
                !d["details"].is_null(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            (srv.to_string(), "watchtower".to_owned(), true),
            (srv.to_string(), "inventory".to_owned(), false),
        ]
    );
    assert_eq!(references(&fast_asked), ["host-1042"]);
    assert_eq!(references(&slow_asked), ["pc-42"]);

    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let (status, outside) = limited
        .call("GET", &format!("/api/assets/{depot}/live-details"), None)
        .await;
    let (_, unknown) = limited
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(outside, unknown, "the same as an asset that does not exist");
    assert!(references(&fast_asked).is_empty());
    let (status, _) = api
        .call(
            "GET",
            &format!("/api/assets/{}/live-details", uuid::Uuid::new_v4()),
            None,
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "unknown, with access to all customers"
    );

    crate::supplied_assets::retire(&db, "watchtower", srv)
        .await
        .unwrap();
    let details = api.get(&format!("/api/assets/{srv}/live-details")).await;
    assert_eq!(details, json!([]));
    assert!(references(&fast_asked).is_empty());
    assert!(references(&slow_asked).is_empty());
}

/// Live details are the agents' to read: an add-on's token does not open them, nor does no one.
#[sqlx::test]
async fn only_agents_read_live_details(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let everything: Vec<String> = crate::addons::SCOPES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let registered =
        crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &[], &everything)
            .await
            .unwrap();
    let bot = Client::new_with_token(&db, &registered.token, api.agent);
    let uri = format!("/api/customers/{brightfield}/assets/live-details");
    let (status, _) = bot.call("GET", &uri, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = Client::anonymous(crate::http::AppState::for_tests(&db))
        .call("GET", &uri, None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// The specification describes the call the core makes to an add-on for live details, as a
/// webhook beside the events: `GET <url>/assets/{reference}`, signed, answered with the state,
/// fields, links and the remote access the add-on offers.
#[test]
fn the_specification_describes_the_live_details_an_addon_serves() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let operation = &spec["webhooks"]["live_details"]["get"];
    let parameters: Vec<&str> = operation["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["reference", "hd-timestamp", "hd-signature"]);
    let answer = &operation["responses"]["200"]["content"]["application/json"]["schema"]["$ref"];
    let name = answer.as_str().unwrap().rsplit('/').next().unwrap();
    let mut fields: Vec<&str> = spec["components"]["schemas"][name]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort();
    assert_eq!(fields, ["fields", "links", "remote_access", "state"]);
}
