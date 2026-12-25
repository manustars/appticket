//! What a row of the ticket list says for the bench beside whose turn it is (docs/domain-rules.md,
//! "Tickets"): the add-on that opened the ticket, and whether one of the ticket's assets has a
//! problem by the asset states the list of assets shows, from the same bulk reads (ADR 0015),
//! within the agent's customer access (ADR 0012).

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::addons::{NAMES_WRITE, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing::{self, Answer, addon_at, fake_bulk_addon, supplied_asset};

/// A ticket `agent` opens by hand for `customer` about `assets`; its number.
async fn opened(agent: &Client, customer: Uuid, title: &str, assets: &[Uuid]) -> i64 {
    let body = json!({"customer_id": customer, "title": title, "asset_ids": assets});
    let ticket = agent
        .does("POST", "/api/tickets", body, StatusCode::CREATED)
        .await;
    ticket["number"].as_i64().unwrap()
}

/// The row of ticket `number` in what the list answers `agent`.
async fn row(agent: &Client, number: i64) -> Value {
    let list = agent.get("/api/tickets").await;
    list.as_array()
        .unwrap()
        .iter()
        .find(|row| row["number"] == number)
        .unwrap_or_else(|| panic!("ticket {number} is not in the list: {list}"))
        .clone()
}

/// A row names the add-on that opened its ticket, by its name and by the display name the add-on
/// gave, as the ticket's page does; a ticket opened by hand names none.
#[sqlx::test]
async fn a_row_names_the_addon_that_opened_the_ticket(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = addon(&db, &api, "watchtower", &[TICKETS_WRITE, NAMES_WRITE]).await;
    let lookout = addon(&db, &api, "lookout", &[TICKETS_WRITE]).await;
    let display_name = json!({"display_name": "WatchTower"});
    let (status, body) = watchtower
        .call("PUT", "/api/addon/display-name", Some(display_name))
        .await;
    assert!(status.is_success(), "{body}");
    let mut by_addon = Vec::new();
    for addon in [&watchtower, &lookout] {
        let ticket = json!({"customer_id": brightfield, "title": "SRV-01: disk full",
                            "description": "Seen at 03:10."});
        let opened = addon
            .does("POST", "/api/addon/tickets", ticket, StatusCode::CREATED)
            .await;
        by_addon.push(opened["number"].as_i64().unwrap());
    }
    let by_hand = opened(&api, brightfield, "Printer jams", &[]).await;

    let named = row(&api, by_addon[0]).await;
    assert_eq!(named["opened_by_addon"], "watchtower");
    assert_eq!(named["opened_by_addon_display_name"], "WatchTower");
    let unnamed = row(&api, by_addon[1]).await;
    assert_eq!(unnamed["opened_by_addon"], "lookout");
    assert_eq!(unnamed["opened_by_addon_display_name"], Value::Null);
    let by_hand = row(&api, by_hand).await;
    assert_eq!(by_hand["opened_by_addon"], Value::Null);
    assert_eq!(by_hand["opened_by_addon_display_name"], Value::Null);
}

/// A row says that one of its ticket's assets has a problem when the asset state of one of them
/// is a problem: not for a warning, an asset left out of the add-on's answer, an asset no add-on
/// knows or a ticket without assets. The add-on is read once for the list of tickets and the list
/// of assets together, and no asset's live details are asked.
#[sqlx::test]
async fn a_row_says_whether_one_of_the_ticket_s_assets_has_a_problem(db: PgPool) {
    let api = Client::new(&db).await;
    let (url, bulk_asked, live_details_asked) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [
            {"reference": "host-1", "state": "problem"},
            {"reference": "host-2", "state": "warning"},
            {"reference": "host-3", "state": "ok"}
        ]}))
    })
    .await;
    addon_at(&db, "watchtower", &url).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let failing = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    let warned = supplied_asset(&db, brightfield, "SRV-02", "watchtower", "host-2").await;
    let fine = supplied_asset(&db, brightfield, "SRV-03", "watchtower", "host-3").await;
    let left_out = supplied_asset(&db, brightfield, "SRV-04", "watchtower", "host-4").await;
    let by_hand = testing::asset(&db, brightfield, "Laptop", "LT-01").await;

    let with_problem = opened(&api, brightfield, "The server is down", &[fine, failing]).await;
    let without = opened(
        &api,
        brightfield,
        "The server is slow",
        &[warned, fine, left_out, by_hand],
    )
    .await;
    let no_assets = opened(&api, brightfield, "A new mailbox", &[]).await;

    assert_eq!(row(&api, with_problem).await["asset_problem"], true);
    assert_eq!(row(&api, without).await["asset_problem"], false);
    assert_eq!(row(&api, no_assets).await["asset_problem"], false);
    let assets = api.get("/api/assets").await;
    let listed = assets.as_array().unwrap();
    let state = |name: &str| listed.iter().find(|a| a["name"] == name).unwrap()["state"].clone();
    assert_eq!(
        state("SRV-01"),
        "problem",
        "the list of assets says the same"
    );
    assert_eq!(
        bulk_asked.lock().unwrap().len(),
        1,
        "one read for both lists"
    );
    assert!(
        live_details_asked.lock().unwrap().is_empty(),
        "the list never asks assets one at a time"
    );
}

/// An add-on that does not answer does not fail the list of tickets: its rows come, and none says
/// that an asset has a problem, as the list of assets shows no state it does not know. An add-on
/// that is switched off is not asked.
#[sqlx::test]
async fn an_addon_that_does_not_answer_leaves_the_list_of_tickets_working(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    // Nothing listens where this add-on is.
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let down = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    addon_at(&db, "watchtower", &down).await;
    let (url, off_asked, _) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [{"reference": "p-1", "state": "problem"}]}))
    })
    .await;
    addon_at(&db, "printers", &url).await;
    crate::addons::set_enabled(&db, "printers", false)
        .await
        .unwrap();
    let srv = supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    let printer = supplied_asset(&db, brightfield, "PRN-01", "printers", "p-1").await;
    let silent = opened(&api, brightfield, "The server is down", &[srv]).await;
    let off = opened(&api, brightfield, "The printer jams", &[printer]).await;

    let (status, list) = api.call("GET", "/api/tickets", None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list.as_array().unwrap().len(), 2, "{list}");
    assert_eq!(row(&api, silent).await["asset_problem"], false);
    assert_eq!(row(&api, off).await["asset_problem"], false);
    assert!(off_asked.lock().unwrap().is_empty(), "switched off");
}

/// An agent limited to some customers reads the same on the rows of their customers' tickets, and
/// no row of another customer's ticket, whatever its assets say.
#[sqlx::test]
async fn an_agent_limited_to_some_customers_reads_the_rows_of_their_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    let (url, _, _) = fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [
            {"reference": "host-1", "state": "problem"},
            {"reference": "host-2", "state": "problem"}
        ]}))
    })
    .await;
    addon_at(&db, "lookout", &url).await;
    let watchtower = addon(&db, &admin, "watchtower", &[TICKETS_WRITE]).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ours = supplied_asset(&db, brightfield, "SRV-01", "lookout", "host-1").await;
    let theirs = supplied_asset(&db, oakmont, "SRV-02", "lookout", "host-2").await;
    let of_brightfield = opened(&admin, brightfield, "The server is down", &[ours]).await;
    let of_oakmont = opened(&admin, oakmont, "The server is down", &[theirs]).await;
    let mut by_addon = Vec::new();
    for customer in [brightfield, oakmont] {
        let ticket = json!({"customer_id": customer, "title": "SRV: disk full",
                            "description": "Seen at 03:10."});
        let opened = watchtower
            .does("POST", "/api/addon/tickets", ticket, StatusCode::CREATED)
            .await;
        by_addon.push(opened["number"].as_i64().unwrap());
    }

    let limited = agent_with(
        &db,
        "limited@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let list = limited.get("/api/tickets").await;
    let mut numbers: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["number"].as_i64().unwrap())
        .collect();
    numbers.sort_unstable();
    assert_eq!(numbers, [of_brightfield, by_addon[0]], "{list}");
    assert!(!numbers.contains(&of_oakmont) && !numbers.contains(&by_addon[1]));
    assert_eq!(row(&limited, of_brightfield).await["asset_problem"], true);
    assert_eq!(
        row(&limited, by_addon[0]).await["opened_by_addon"],
        "watchtower"
    );
}
