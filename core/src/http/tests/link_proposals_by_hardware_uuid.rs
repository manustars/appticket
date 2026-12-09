//! Link proposals by hardware UUID, through the add-on API with the add-ons' tokens and the agents'
//! API: an add-on that would create an asset gets a proposal for the customer's asset with the same
//! hardware UUID first, else the same serial number, else the same name, and never one for an asset
//! whose hardware UUID differs from the one it sent.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon};
use crate::addons::CATALOG_WRITE;
use crate::testing;

/// An invented hardware UUID, as the core keeps it: the front desk computer of Brightfield.
const FRONT_DESK_UUID: &str = "5e1c7a92-3d4b-4f86-a0e9-71b2c8d6f304";
/// Another one, of another machine.
const OTHER_MACHINE_UUID: &str = "c94f2b17-8a6e-4d30-b5c1-2e7d9f0a6b48";
/// The front desk computer's, once its motherboard was replaced.
const NEW_BOARD_UUID: &str = "2b6f0d48-91c3-4a7e-b5d2-6e8f1a3c9b07";

/// Supplies, as `addon`, the laptop of `customer` it knows by `reference` called `name`, with
/// `extra` fields; returns the status and the answer.
async fn supply(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> (StatusCode, Value) {
    let mut asset = json!({"reference": reference, "customer_id": customer, "kind": "Laptop",
        "name": name});
    asset
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    addon.call("POST", "/api/addon/assets", Some(asset)).await
}

/// Supplies, as `addon`, an asset that is created; returns its id.
async fn created(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> String {
    let (status, json) = supply(addon, customer, reference, name, extra).await;
    assert_eq!(status, StatusCode::CREATED, "{name}: {json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Supplies, as `addon`, an asset that gets a link proposal instead; returns the proposal.
async fn proposed(
    addon: &Client,
    customer: Uuid,
    reference: &str,
    name: &str,
    extra: Value,
) -> Value {
    let (status, json) = supply(addon, customer, reference, name, extra).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{name}: {json}");
    json
}

/// What a proposal says of itself: the asset it proposes, by what, and the hardware UUID the add-on
/// sent last.
fn reason(proposal: &Value) -> (&Value, &Value, &Value) {
    (
        &proposal["asset_id"],
        &proposal["matched_by"],
        &proposal["hardware_uuid"],
    )
}

/// Brightfield's front desk computer is WIN-3K2F8QJ1 in netscope and PC-FRONTDESK in watchtower:
/// the names differ, the hardware UUID does not, so watchtower gets a proposal by hardware UUID,
/// whatever the case and braces each sent it with, and an agent accepting it links watchtower to
/// netscope's asset.
#[sqlx::test]
async fn a_second_addon_with_the_same_hardware_uuid_under_another_name_gets_a_proposal_by_it(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let pc = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": "{5E1C7A92-3D4B-4F86-A0E9-71B2C8D6F304}"}),
    )
    .await;

    let proposal = proposed(
        &watchtower,
        brightfield,
        "host-1042",
        "PC-FRONTDESK",
        json!({"hardware_uuid": " 5e1c7a92-3d4b-4f86-a0e9-71b2c8d6f304 "}),
    )
    .await;
    assert_eq!(
        (
            reason(&proposal),
            &proposal["asset_name"],
            &proposal["name"]
        ),
        (
            (&json!(pc), &json!("hardware_uuid"), &json!(FRONT_DESK_UUID)),
            &json!("WIN-3K2F8QJ1"),
            &json!("PC-FRONTDESK")
        ),
        "{proposal}"
    );
    let open = api
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    assert_eq!(
        open,
        json!([proposal]),
        "agents see it as the add-on was answered"
    );

    let (status, json) = api
        .call(
            "POST",
            &format!(
                "/api/asset-link-proposals/{}/accept",
                proposal["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(
        shown
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (&a["id"], &a["source_addon"], &a["linked_addons"]))
            .collect::<Vec<_>>(),
        [(
            &json!(pc),
            &json!("netscope"),
            &json!([{"addon": "watchtower", "addon_display_name": null, "reference": "host-1042"}])
        )],
        "one asset, watchtower linked to it: {shown}"
    );
}

/// An asset an agent enters by hand for `customer` (it has no hardware UUID) called `name`, with
/// `extra` fields; returns its id.
async fn by_hand(api: &Client, customer: Uuid, kind: Uuid, name: &str, extra: Value) -> String {
    let mut asset = json!({"kind_id": kind, "name": name});
    asset
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{customer}/assets"),
            Some(asset),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Two hardware UUIDs that both exist and differ are two machines: the same name, or the same
/// serial number, gets no proposal, and the add-on creates its own asset.
#[sqlx::test]
async fn the_same_name_or_serial_number_with_another_hardware_uuid_gets_no_proposal(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    created(
        &netscope,
        brightfield,
        "n-1",
        "PC-0042",
        json!({"serial_number": "SN-0042", "hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;

    for (reference, name, serial) in [
        ("host-1", "pc-0042", None),
        ("host-2", "PC-0099", Some("sn-0042")),
        ("host-3", "PC-0042", Some("SN-0042")),
    ] {
        let (status, json) = supply(
            &watchtower,
            brightfield,
            reference,
            name,
            json!({"serial_number": serial, "hardware_uuid": OTHER_MACHINE_UUID}),
        )
        .await;
        assert_eq!(
            (status, &json["source_addon"], &json["hardware_uuid"]),
            (
                StatusCode::CREATED,
                &json!("watchtower"),
                &json!(OTHER_MACHINE_UUID)
            ),
            "{reference}: {json}"
        );
    }
    assert_eq!(
        api.get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await,
        json!([])
    );
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(shown.as_array().unwrap().len(), 4, "{shown}");
}

/// The assets of another machine are left out before the oldest is taken: an older asset with
/// another hardware UUID does not hide a younger one with the same serial number, or the same name,
/// and no hardware UUID.
#[sqlx::test]
async fn an_older_asset_with_another_hardware_uuid_does_not_hide_a_younger_match(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    created(
        &netscope,
        brightfield,
        "n-1",
        "PC-0042",
        json!({"serial_number": "SN-0042", "hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
    created(
        &netscope,
        brightfield,
        "n-2",
        "PC-0050",
        json!({"hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
    let same_serial = by_hand(
        &api,
        brightfield,
        laptop,
        "Reception laptop",
        json!({"serial_number": "SN-0042"}),
    )
    .await;
    let same_name = by_hand(&api, brightfield, laptop, "PC-0050", json!({})).await;

    let by_serial = proposed(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({"serial_number": "sn-0042", "hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_eq!(
        reason(&by_serial),
        (
            &json!(same_serial),
            &json!("serial_number"),
            &json!(FRONT_DESK_UUID)
        ),
        "{by_serial}"
    );
    let by_name = proposed(
        &watchtower,
        brightfield,
        "host-2",
        "pc-0050",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_eq!(
        reason(&by_name),
        (&json!(same_name), &json!("name"), &json!(FRONT_DESK_UUID)),
        "{by_name}"
    );
}

/// A hardware UUID match wins over a serial number and a name match with another asset of the
/// customer, older as it may be.
#[sqlx::test]
async fn a_hardware_uuid_match_wins_over_a_serial_number_or_name_match_with_another_asset(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    by_hand(
        &api,
        brightfield,
        laptop,
        "PC-FRONTDESK",
        json!({"serial_number": "SN-0042"}),
    )
    .await;
    let same_machine = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;

    let proposal = proposed(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({"serial_number": "SN-0042", "hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    assert_eq!(
        reason(&proposal),
        (
            &json!(same_machine),
            &json!("hardware_uuid"),
            &json!(FRONT_DESK_UUID)
        ),
        "{proposal}"
    );
}

/// A hardware UUID missing on either side, or one that identifies no machine, blocks nothing:
/// matching by serial number and name is as before, a hardware UUID on one side only included.
#[sqlx::test]
async fn without_a_hardware_uuid_on_both_sides_serial_number_and_name_match_as_before(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let with_uuid = created(
        &netscope,
        brightfield,
        "n-1",
        "PC-0042",
        json!({"serial_number": "SN-0042", "hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let without_uuid = by_hand(
        &api,
        brightfield,
        laptop,
        "PC-0050",
        json!({"serial_number": "SN-0050"}),
    )
    .await;

    for (reference, name, extra, asset, matched_by, shown) in [
        // None sent, for an asset that has one.
        ("host-1", "pc-0042", json!({}), &with_uuid, "name", None),
        (
            "host-2",
            "Reception laptop",
            json!({"serial_number": "sn-0042"}),
            &with_uuid,
            "serial_number",
            None,
        ),
        // A placeholder or a malformed value, stored as none.
        (
            "host-3",
            "PC-0042",
            json!({"hardware_uuid": "00000000-0000-0000-0000-000000000000"}),
            &with_uuid,
            "name",
            None,
        ),
        (
            "host-4",
            "Spare laptop",
            json!({"serial_number": "SN-0042", "hardware_uuid": "not a uuid"}),
            &with_uuid,
            "serial_number",
            None,
        ),
        // One sent, for an asset that has none.
        (
            "host-5",
            "PC-0050",
            json!({"hardware_uuid": OTHER_MACHINE_UUID}),
            &without_uuid,
            "name",
            Some(OTHER_MACHINE_UUID),
        ),
        (
            "host-6",
            "Kiosk",
            json!({"serial_number": "sn-0050", "hardware_uuid": OTHER_MACHINE_UUID}),
            &without_uuid,
            "serial_number",
            Some(OTHER_MACHINE_UUID),
        ),
        // None on either side.
        ("host-7", "pc-0050", json!({}), &without_uuid, "name", None),
        (
            "host-8",
            "Kiosk",
            json!({"serial_number": "SN-0050"}),
            &without_uuid,
            "serial_number",
            None,
        ),
    ] {
        let proposal = proposed(&watchtower, brightfield, reference, name, extra).await;
        assert_eq!(
            reason(&proposal),
            (&json!(asset), &json!(matched_by), &json!(shown)),
            "{reference}: {proposal}"
        );
    }
}

/// Sending the asset again while its proposal is open updates the hardware UUID it shows, as the
/// name and serial number, and leaves the asset it proposes and the reason: an agent decides, even
/// when the hardware UUID sent now is another machine's or none. Beside it, the proposal shows the
/// hardware UUID the asset it proposes has now, so that agents see when the two differ.
#[sqlx::test]
async fn an_open_proposal_shows_the_hardware_uuid_the_addon_sent_last(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let by_name = by_hand(&api, brightfield, laptop, "PC-0050", json!({})).await;
    let same_machine = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let first = proposed(&watchtower, brightfield, "host-1", "PC-0050", json!({})).await;
    assert_eq!(
        reason(&first),
        (&json!(by_name), &json!("name"), &Value::Null),
        "{first}"
    );

    // Now with the hardware UUID of netscope's asset: the proposal stays the one by name.
    let again = proposed(
        &watchtower,
        brightfield,
        "host-1",
        "PC-0050",
        json!({"hardware_uuid": "{5E1C7A92-3D4B-4F86-A0E9-71B2C8D6F304}"}),
    )
    .await;
    assert_eq!(
        (&again["id"], reason(&again)),
        (
            &first["id"],
            (&json!(by_name), &json!("name"), &json!(FRONT_DESK_UUID))
        ),
        "{again}"
    );

    let by_uuid = proposed(
        &watchtower,
        brightfield,
        "host-2",
        "PC-FRONTDESK",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    for (extra, sent) in [
        (
            json!({"hardware_uuid": OTHER_MACHINE_UUID}),
            json!(OTHER_MACHINE_UUID),
        ),
        (json!({}), Value::Null),
    ] {
        let again = proposed(&watchtower, brightfield, "host-2", "PC-FRONTDESK", extra).await;
        assert_eq!(
            (&again["id"], reason(&again), &again["asset_hardware_uuid"]),
            (
                &by_uuid["id"],
                (&json!(same_machine), &json!("hardware_uuid"), &sent),
                &json!(FRONT_DESK_UUID)
            ),
            "{again}"
        );
    }
    // The source of the asset it proposes supplies another hardware UUID, of a new motherboard.
    let (status, json) = supply(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": NEW_BOARD_UUID}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let open = api
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    assert_eq!(
        open.as_array()
            .unwrap()
            .iter()
            .map(|p| (&p["id"], &p["hardware_uuid"], &p["asset_hardware_uuid"]))
            .collect::<Vec<_>>(),
        [
            (&first["id"], &json!(FRONT_DESK_UUID), &Value::Null),
            (&by_uuid["id"], &Value::Null, &json!(NEW_BOARD_UUID))
        ],
        "agents see what the add-on sent last: {open}"
    );
}

/// Proposals stay within one customer: the same hardware UUID at another customer proposes
/// nothing, and the add-on creates its own asset.
#[sqlx::test]
async fn the_same_hardware_uuid_at_another_customer_proposes_nothing(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    created(
        &netscope,
        oakmont,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;

    created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-FRONTDESK",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    for customer in [brightfield, oakmont] {
        assert_eq!(
            api.get(&format!("/api/customers/{customer}/asset-link-proposals"))
                .await,
            json!([])
        );
    }
}

/// The hardware UUID step, as the others, leaves out retired assets, the add-on's own and those it
/// is linked to: the same hardware UUID on them proposes nothing, and the add-on creates its own
/// asset.
#[sqlx::test]
async fn retired_own_and_linked_assets_with_the_same_hardware_uuid_propose_nothing(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    // Retired by its source.
    let retired = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let (status, json) = netscope
        .call("POST", &format!("/api/addon/assets/{retired}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    // Watchtower's own.
    created(
        &watchtower,
        brightfield,
        "host-1",
        "PC-BACKOFFICE",
        json!({"hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
    // One watchtower is linked to, by accepting the proposal by hardware UUID it got.
    created(
        &netscope,
        brightfield,
        "n-2",
        "WIN-7Q4M2ZK8",
        json!({"hardware_uuid": NEW_BOARD_UUID}),
    )
    .await;
    let proposal = proposed(
        &watchtower,
        brightfield,
        "host-2",
        "PC-STORE",
        json!({"hardware_uuid": NEW_BOARD_UUID}),
    )
    .await;
    let (status, json) = api
        .call(
            "POST",
            &format!(
                "/api/asset-link-proposals/{}/accept",
                proposal["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    for (reference, uuid) in [
        ("host-3", FRONT_DESK_UUID),
        ("host-4", OTHER_MACHINE_UUID),
        ("host-5", NEW_BOARD_UUID),
    ] {
        let (status, json) = supply(
            &watchtower,
            brightfield,
            reference,
            &format!("PC-{reference}"),
            json!({"hardware_uuid": uuid}),
        )
        .await;
        assert_eq!(
            (status, &json["source_addon"]),
            (StatusCode::CREATED, &json!("watchtower")),
            "{reference}: {json}"
        );
    }
    assert_eq!(
        api.get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await,
        json!([])
    );
}

/// A proposal recorded by name whose add-on then sends a hardware UUID other than the asset's is
/// between two machines: agents may only discard it, since accepting is refused, and the asset is
/// left as it was.
#[sqlx::test]
async fn a_proposal_whose_hardware_uuids_come_to_differ_is_refused_acceptance_but_discarded(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let pc = created(
        &netscope,
        brightfield,
        "n-1",
        "PC-0050",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let first = proposed(&watchtower, brightfield, "host-1", "pc-0050", json!({})).await;
    let again = proposed(
        &watchtower,
        brightfield,
        "host-1",
        "pc-0050",
        json!({"hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
    assert_eq!(
        (&again["id"], reason(&again), &again["asset_hardware_uuid"]),
        (
            &first["id"],
            (&json!(pc), &json!("name"), &json!(OTHER_MACHINE_UUID)),
            &json!(FRONT_DESK_UUID)
        ),
        "{again}"
    );
    let shown_before = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;

    let id = first["id"].as_str().unwrap();
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/asset-link-proposals/{id}/accept"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["error"],
        format!(
            "The add-on watchtower sends the hardware UUID {OTHER_MACHINE_UUID} and PC-0050 has \
             {FRONT_DESK_UUID}: they are two machines, so the link proposal can only be \
             discarded."
        )
    );
    assert_eq!(
        api.get(&format!("/api/customers/{brightfield}/assets"))
            .await,
        shown_before,
        "the asset is left as it was, without a linked add-on"
    );
    let open = api
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    assert_eq!(open[0]["id"], first["id"], "still open: {open}");

    let (status, json) = api
        .call(
            "POST",
            &format!("/api/asset-link-proposals/{id}/discard"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    created(
        &watchtower,
        brightfield,
        "host-1",
        "pc-0050",
        json!({"hardware_uuid": OTHER_MACHINE_UUID}),
    )
    .await;
}

/// The two proposals by hardware UUID watchtower gets at `customer`, whose computers netscope
/// supplied first: one to accept and one to discard.
async fn two_proposals_by_hardware_uuid(
    netscope: &Client,
    watchtower: &Client,
    customer: Uuid,
    prefix: &str,
) -> [String; 2] {
    let mut proposals = Vec::new();
    for (n, uuid) in [(1, FRONT_DESK_UUID), (2, OTHER_MACHINE_UUID)] {
        created(
            netscope,
            customer,
            &format!("n-{prefix}-{n}"),
            &format!("WIN-{prefix}-{n}"),
            json!({"hardware_uuid": uuid}),
        )
        .await;
        let proposal = proposed(
            watchtower,
            customer,
            &format!("host-{prefix}-{n}"),
            &format!("PC-{prefix}-{n}"),
            json!({"hardware_uuid": uuid}),
        )
        .await;
        assert_eq!(proposal["matched_by"], "hardware_uuid", "{proposal}");
        proposals.push(proposal["id"].as_str().unwrap().to_owned());
    }
    proposals.try_into().unwrap()
}

/// An agent limited to Brightfield sees and decides Brightfield's proposals by hardware UUID, and
/// Oakmont's, with the same hardware UUIDs, do not exist for them: the very answers given for ones
/// that do not exist, and Oakmont's stay open.
#[sqlx::test]
async fn a_limited_agent_sees_and_decides_proposals_by_hardware_uuid_only_for_their_customers(
    db: PgPool,
) {
    use crate::customer_access::CustomerAccess;
    use crate::roles::Permission;
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let [bf_accept, bf_discard] =
        two_proposals_by_hardware_uuid(&netscope, &watchtower, brightfield, "BF").await;
    let [om_accept, om_discard] =
        two_proposals_by_hardware_uuid(&netscope, &watchtower, oakmont, "OM").await;
    let lena = super::agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let seen = lena
        .get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await;
    assert_eq!(
        seen.as_array()
            .unwrap()
            .iter()
            .map(|p| (p["id"].as_str().unwrap(), &p["hardware_uuid"]))
            .collect::<Vec<_>>(),
        [
            (bf_accept.as_str(), &json!(FRONT_DESK_UUID)),
            (bf_discard.as_str(), &json!(OTHER_MACHINE_UUID))
        ],
        "{seen}"
    );
    let missing = Uuid::new_v4();
    for (oakmont_uri, missing_uri) in [
        (
            format!("/api/customers/{oakmont}/asset-link-proposals"),
            format!("/api/customers/{missing}/asset-link-proposals"),
        ),
        (
            format!("/api/asset-link-proposals/{om_accept}/accept"),
            format!("/api/asset-link-proposals/{missing}/accept"),
        ),
        (
            format!("/api/asset-link-proposals/{om_discard}/discard"),
            format!("/api/asset-link-proposals/{missing}/discard"),
        ),
    ] {
        let method = if oakmont_uri.ends_with("proposals") {
            "GET"
        } else {
            "POST"
        };
        let refused = lena.call(method, &oakmont_uri, None).await;
        assert_eq!(refused.0, StatusCode::NOT_FOUND, "{oakmont_uri}");
        assert_eq!(
            refused,
            lena.call(method, &missing_uri, None).await,
            "{oakmont_uri}"
        );
    }
    for uri in [
        format!("/api/asset-link-proposals/{bf_accept}/accept"),
        format!("/api/asset-link-proposals/{bf_discard}/discard"),
    ] {
        let (status, json) = lena.call("POST", &uri, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {json}");
    }

    assert_eq!(
        lena.get(&format!(
            "/api/customers/{brightfield}/asset-link-proposals"
        ))
        .await,
        json!([])
    );
    let still_open = api
        .get(&format!("/api/customers/{oakmont}/asset-link-proposals"))
        .await;
    assert_eq!(
        still_open
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [om_accept.as_str(), om_discard.as_str()],
        "Oakmont's unchanged: {still_open}"
    );
}

/// An add-on built on the SDK reads the core's 202 for a proposal by hardware UUID: matched by it,
/// with the hardware UUID the core kept.
#[sqlx::test]
async fn an_addon_built_on_the_sdk_reads_a_proposal_by_hardware_uuid(db: PgPool) {
    use hd_addon_sdk::Client as Sdk;
    use hd_addon_sdk::api::{MatchedBy, Supplied, SuppliedAsset, SuppliedDetails};

    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let netscope = addon(&db, &api, "netscope", &[CATALOG_WRITE]).await;
    let pc = created(
        &netscope,
        brightfield,
        "n-1",
        "WIN-3K2F8QJ1",
        json!({"hardware_uuid": FRONT_DESK_UUID}),
    )
    .await;
    let registered = crate::addons::register(
        &db,
        "watchtower",
        "http://127.0.0.1:9",
        &[],
        &[CATALOG_WRITE.to_owned()],
    )
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::http::router(crate::http::AppState::for_tests(&db));
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });
    let sdk = Sdk::new(&url, &registered.token).unwrap();

    let supplied = sdk
        .supply_asset(&SuppliedAsset {
            reference: "host-1042".into(),
            customer_id: brightfield,
            details: SuppliedDetails {
                kind: "Laptop".into(),
                name: "PC-FRONTDESK".into(),
                serial_number: None,
                hardware_uuid: Some("{5E1C7A92-3D4B-4F86-A0E9-71B2C8D6F304}".into()),
                site: None,
            },
        })
        .await
        .unwrap();
    let Supplied::LinkProposed(proposal) = supplied else {
        panic!("no link proposal: {supplied:?}");
    };
    assert_eq!(
        (
            proposal.asset_id.to_string(),
            proposal.matched_by,
            proposal.hardware_uuid.as_deref()
        ),
        (pc, MatchedBy::HardwareUuid, Some(FRONT_DESK_UUID))
    );
}
