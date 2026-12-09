//! The name of its system an add-on gives, as it is written ("MeshCentral"), with its token
//! (sdk/README.md, "Display name"): agents read it wherever the agents' API names the add-on,
//! beside its registered name, and the core's sentences to agents name the add-on by it. An add-on
//! that gives none is named by its registered name, as before.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, addon};
use crate::addons::{CATALOG_WRITE, NAMES_WRITE, PROPOSALS_WRITE, TICKETS_READ, TICKETS_WRITE};
use crate::testing::{self, Answer};

/// Gives `name` as the add-on's display name, expecting `status`; the body answered.
async fn give(addon: &Client, name: Value, status: StatusCode) -> Value {
    let (answered, body) = addon
        .call(
            "PUT",
            "/api/addon/display-name",
            Some(json!({"display_name": name})),
        )
        .await;
    assert_eq!(answered, status, "{body}");
    body
}

/// The display name of the add-on `name` as those who manage add-ons read it.
async fn display_name(api: &Client, name: &str) -> Value {
    let addons = api.get("/api/admin/addons").await;
    addons
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name)
        .unwrap_or_else(|| panic!("no add-on {name} in {addons}"))["display_name"]
        .clone()
}

/// `addon` at `url`, a fake add-on, with the token of an add-on that has `scopes`.
async fn addon_at(db: &PgPool, api: &Client, name: &str, url: &str, scopes: &[&str]) -> Client {
    let scopes: Vec<String> = scopes.iter().map(|s| (*s).to_owned()).collect();
    let registered = crate::addons::register(db, name, url, &[], &scopes)
        .await
        .unwrap();
    Client::new_with_token(db, &registered.token, api.agent)
}

#[sqlx::test]
async fn agents_read_the_display_name_wherever_an_addon_is_named(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    // Both add-ons answer the bulk read and the live details of every asset.
    let (url, _, _) = testing::fake_bulk_addon(|| {
        Answer::Json(json!({"assets": [{"reference": "host-1", "state": "ok"},
                                       {"reference": "srv-01", "state": "ok"}]}))
    })
    .await;
    let scopes = [
        CATALOG_WRITE,
        TICKETS_READ,
        TICKETS_WRITE,
        PROPOSALS_WRITE,
        NAMES_WRITE,
    ];
    let watchtower = addon_at(&db, &api, "watchtower", &url, &scopes).await;
    let lookout = addon_at(&db, &api, "lookout", &url, &[CATALOG_WRITE]).await;
    give(&watchtower, json!(" WatchTower "), StatusCode::NO_CONTENT).await;

    // Administration, Add-ons, and the order of add-ons.
    assert_eq!(display_name(&api, "watchtower").await, "WatchTower");
    assert_eq!(display_name(&api, "lookout").await, Value::Null);
    let order = api.get("/api/admin/addons/live-details-order").await;
    assert_eq!(
        order,
        json!({"addons": ["watchtower", "lookout"], "display_names": ["WatchTower", null]})
    );
    // The order read is the order set, its display names left out.
    let (status, body) = api
        .call("PUT", "/api/admin/addons/live-details-order", Some(order))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // An asset and its add-ons: its source and the add-on linked to it.
    let srv = testing::supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    testing::link_addon(&db, srv, "lookout", "srv-01").await;
    let asset = api.get(&format!("/api/assets/{srv}")).await;
    assert_eq!(asset["source_addon"], "watchtower");
    assert_eq!(asset["source_addon_display_name"], "WatchTower");
    assert_eq!(
        asset["linked_addons"],
        json!([{"addon": "lookout", "addon_display_name": null, "reference": "srv-01"}])
    );
    let listed = api.get("/api/assets").await;
    let states: Vec<(Value, Value)> = listed[0]["state_by_addon"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["addon"].clone(), e["addon_display_name"].clone()))
        .collect();
    assert_eq!(
        states,
        [
            (json!("watchtower"), json!("WatchTower")),
            (json!("lookout"), Value::Null)
        ]
    );
    let live = api.get(&format!("/api/assets/{srv}/live-details")).await;
    let named: Vec<(Value, Value)> = live
        .as_array()
        .unwrap()
        .iter()
        .map(|d| (d["addon"].clone(), d["addon_display_name"].clone()))
        .collect();
    assert_eq!(
        named,
        [
            (json!("watchtower"), json!("WatchTower")),
            (json!("lookout"), Value::Null)
        ]
    );

    // A ticket the add-on opened, its note and its proposal.
    let (status, opened) = watchtower
        .call(
            "POST",
            "/api/addon/tickets",
            Some(
                json!({"customer_id": brightfield, "title": "SRV-01: disk full",
                        "description": "Seen at 03:10.", "asset_ids": [srv]}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let number = opened["number"].as_i64().unwrap();
    let (status, body) = watchtower
        .call(
            "POST",
            &format!("/api/addon/tickets/{number}/notes"),
            Some(json!({"body": "Still full at 03:20."})),
        )
        .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = watchtower
        .call(
            "POST",
            "/api/addon/proposals",
            Some(
                json!({"ticket_number": number, "rationale": "The disk is full.",
                        "content": {"kind": "priority", "priority": "high"}}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["opened_by_addon"], "watchtower");
    assert_eq!(ticket["opened_by_addon_display_name"], "WatchTower");
    // Add-ons reading the ticket read it too (sdk/README.md, Tickets).
    let read = watchtower
        .get(&format!("/api/addon/tickets/{number}"))
        .await;
    assert_eq!(read["opened_by_addon"], "watchtower");
    assert_eq!(read["opened_by_addon_display_name"], "WatchTower");
    assert_eq!(ticket["proposals"][0]["addon"], "watchtower");
    assert_eq!(ticket["proposals"][0]["addon_display_name"], "WatchTower");
    let note = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "note")
        .unwrap_or_else(|| panic!("no note in {ticket}"));
    assert_eq!(note["author_name"], "watchtower");
    assert_eq!(note["by_addon"], true);
    assert_eq!(note["addon_display_name"], "WatchTower");
    let live = api
        .get(&format!("/api/tickets/{number}/assets/live-details"))
        .await;
    assert_eq!(live[0]["addon_display_name"], "WatchTower");

    // The name list of its system.
    let (status, body) = watchtower
        .call(
            "PUT",
            "/api/addon/names",
            Some(json!({"system": "Watchtower", "names": [{"name": "Brightfield"}]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let lists = api.get("/api/external-references/names").await;
    assert_eq!(lists[0]["addon"], "watchtower");
    assert_eq!(lists[0]["addon_display_name"], "WatchTower");

    // A link proposal of the add-on that gives none, until it gives one at its next start.
    testing::asset(&db, brightfield, "Laptop", "PC-0042").await;
    let (status, proposal) = lookout
        .call(
            "POST",
            "/api/addon/assets",
            Some(
                json!({"reference": "pc-42", "customer_id": brightfield, "kind": "Laptop",
                        "name": "PC-0042"}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{proposal}");
    let proposals = format!("/api/customers/{brightfield}/asset-link-proposals");
    let read = api.get(&proposals).await;
    assert_eq!(read[0]["addon"], "lookout");
    assert_eq!(read[0]["addon_display_name"], Value::Null);
    give(&lookout, json!("Lookout"), StatusCode::NO_CONTENT).await;
    assert_eq!(
        api.get(&proposals).await[0]["addon_display_name"],
        "Lookout"
    );
    assert_eq!(
        api.get(&format!("/api/assets/{srv}")).await["linked_addons"][0]["addon_display_name"],
        "Lookout"
    );
}

/// A display name is trimmed, at most 50 characters and without control characters; an empty one,
/// or null, means the add-on gives none, while a body without it is refused. What does not fit is
/// refused with a sentence, and the name given before stays. Only an add-on's token gives one.
#[sqlx::test]
async fn a_display_name_is_trimmed_and_at_most_fifty_characters(db: PgPool) {
    let api = Client::new(&db).await;
    let watchtower = addon(&db, &api, "watchtower", &[]).await;

    let fifty = "é".repeat(50);
    give(&watchtower, json!(fifty), StatusCode::NO_CONTENT).await;
    assert_eq!(display_name(&api, "watchtower").await, json!(fifty));

    let refused = give(&watchtower, json!("é".repeat(51)), StatusCode::CONFLICT).await;
    assert!(
        refused["error"]
            .as_str()
            .unwrap()
            .ends_with("is longer than 50 characters."),
        "{refused}"
    );
    let refused = give(&watchtower, json!("Watch\ntower"), StatusCode::CONFLICT).await;
    assert_eq!(
        refused["error"],
        r#"The display name "Watch\ntower" holds a control character."#
    );
    assert_eq!(display_name(&api, "watchtower").await, json!(fifty));

    give(&watchtower, json!("  "), StatusCode::NO_CONTENT).await;
    assert_eq!(display_name(&api, "watchtower").await, Value::Null);
    give(&watchtower, json!("WatchTower"), StatusCode::NO_CONTENT).await;
    // A body that forgets the name does not clear it: only null or an empty one does.
    let (status, body) = watchtower
        .call("PUT", "/api/addon/display-name", Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(display_name(&api, "watchtower").await, json!("WatchTower"));
    give(&watchtower, Value::Null, StatusCode::NO_CONTENT).await;
    assert_eq!(display_name(&api, "watchtower").await, Value::Null);

    let (status, _) = api
        .call(
            "PUT",
            "/api/addon/display-name",
            Some(json!({"display_name": "Mine"})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "an agent's session gives none"
    );
}

/// The core's sentences to agents name an add-on by its display name, and by its registered name
/// when it gives none.
#[sqlx::test]
async fn the_core_names_an_addon_to_agents_by_its_display_name(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = addon(&db, &api, "watchtower", &[]).await;
    addon(&db, &api, "lookout", &[]).await;
    give(&watchtower, json!("WatchTower"), StatusCode::NO_CONTENT).await;
    let srv = testing::supplied_asset(&db, brightfield, "SRV-01", "watchtower", "host-1").await;
    let pc = testing::supplied_asset(&db, brightfield, "PC-0042", "lookout", "pc-42").await;

    for (asset, named) in [(srv, "WatchTower"), (pc, "lookout")] {
        let (status, body) = api
            .call("POST", &format!("/api/assets/{asset}/retire"), None)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(
            body["error"]
                .as_str()
                .unwrap()
                .contains(&format!("comes from the add-on {named}: only its source")),
            "{body}"
        );
    }

    let (status, body) = api
        .call(
            "PUT",
            "/api/admin/addons/live-details-order",
            Some(json!({"addons": ["watchtower", "watchtower", "lookout"]})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["error"],
        "The order names the add-on WatchTower twice: list each add-on once."
    );
    let (status, body) = api
        .call(
            "PUT",
            "/api/admin/addons/live-details-order",
            Some(json!({"addons": ["lookout"]})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .starts_with("The order leaves out the add-on WatchTower: "),
        "{body}"
    );
}
