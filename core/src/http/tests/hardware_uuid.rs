//! The hardware UUID an add-on supplies with an asset, through the add-on API with its token, as
//! the add-on and agents read it back.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, addon};
use crate::addons::{CATALOG_WRITE, CONFLICTS_WRITE, DIRECTORY_READ};
use crate::testing;

/// An invented hardware UUID, as the core keeps it.
const PC_UUID: &str = "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13";
/// Another one, of a machine whose motherboard was replaced.
const NEW_BOARD_UUID: &str = "2b6f0d48-91c3-4a7e-b5d2-6e8f1a3c9b07";

/// The asset the add-on supplies with `reference`, with `extra` fields.
fn supplied(customer: impl serde::Serialize, reference: &str, extra: Value) -> Value {
    let mut asset = json!({"reference": reference, "customer_id": customer, "kind": "Laptop",
        "name": "PC-0042", "serial_number": "SN-0042"});
    asset
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    asset
}

#[sqlx::test]
async fn an_addon_supplies_a_hardware_uuid_in_any_case_and_reads_it_back_normalised(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE, DIRECTORY_READ]).await;

    let (status, created) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(supplied(
                brightfield,
                "host-1042",
                json!({"hardware_uuid": "{7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13}"}),
            )),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["hardware_uuid"], PC_UUID, "{created}");
    let read = watchtower
        .get(&format!("/api/addon/customers/{brightfield}/assets"))
        .await;
    assert_eq!(read[0]["hardware_uuid"], PC_UUID, "{read}");
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(
        (&shown[0]["serial_number"], &shown[0]["hardware_uuid"]),
        (&json!("SN-0042"), &json!(PC_UUID)),
        "agents see it beside the serial number"
    );
}

/// Each supply sends the whole asset, the hardware UUID with the rest: its source updates it, and
/// clears it by leaving it out; agents giving the asset a holder leave it.
#[sqlx::test]
async fn the_source_updates_the_hardware_uuid_and_clears_it_by_leaving_it_out(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;
    let supply = |extra: Value| {
        let watchtower = &watchtower;
        async move {
            let (status, json) = watchtower
                .call(
                    "POST",
                    "/api/addon/assets",
                    Some(supplied(brightfield, "host-1042", extra)),
                )
                .await;
            assert!(status.is_success(), "{json}");
            json
        }
    };
    let shown = || async {
        api.get(&format!("/api/customers/{brightfield}/assets"))
            .await[0]["hardware_uuid"]
            .clone()
    };

    let id = supply(json!({"hardware_uuid": PC_UUID})).await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/assets/{id}"),
            Some(
                json!({"kind_id": laptop, "name": "PC-0042", "serial_number": "SN-0042",
                "holder_id": ada}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(shown().await, PC_UUID, "giving a holder leaves it");

    let replaced =
        supply(json!({"hardware_uuid": " \t2B6F0D48-91C3-4A7E-B5D2-6E8F1A3C9B07\n"})).await;
    assert_eq!(replaced["hardware_uuid"], NEW_BOARD_UUID, "{replaced}");
    assert_eq!(shown().await, NEW_BOARD_UUID);
    let cleared = supply(json!({})).await;
    assert_eq!(cleared["hardware_uuid"], Value::Null, "{cleared}");
    assert_eq!(shown().await, Value::Null);
    supply(json!({"hardware_uuid": PC_UUID})).await;
    supply(json!({"hardware_uuid": null})).await;
    assert_eq!(shown().await, Value::Null, "null is none too");

    // Updated by its id, likewise.
    let update = |body: Value| {
        let (watchtower, id) = (&watchtower, &id);
        async move {
            let (status, json) = watchtower
                .call("PUT", &format!("/api/addon/assets/{id}"), Some(body))
                .await;
            assert_eq!(status, StatusCode::OK, "{json}");
            json
        }
    };
    let updated = update(json!({"kind": "Laptop", "name": "PC-0042",
        "hardware_uuid": "{2b6f0d48-91c3-4a7e-b5d2-6e8f1a3c9b07}"}))
    .await;
    assert_eq!(updated["hardware_uuid"], NEW_BOARD_UUID, "{updated}");
    let updated = update(json!({"kind": "Laptop", "name": "PC-0042"})).await;
    assert_eq!(updated["hardware_uuid"], Value::Null, "{updated}");
    assert_eq!(shown().await, Value::Null);
}

/// A placeholder or a value that is not a UUID in the 8-4-4-4-12 form is stored as none, and the
/// asset is supplied all the same: the add-on need not filter what its system reports.
#[sqlx::test]
async fn placeholders_and_malformed_hardware_uuids_are_stored_as_none(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let watchtower = addon(&db, &api, "watchtower", &[CATALOG_WRITE]).await;

    let (status, created) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(supplied(
                brightfield,
                "host-7",
                json!({"hardware_uuid": "03000200-0400-0500-0006-000700080009"}),
            )),
        )
        .await;
    assert_eq!(
        (status, &created["hardware_uuid"]),
        (StatusCode::CREATED, &Value::Null),
        "{created}"
    );

    for sent in [
        // The placeholders some firmware reports, however they are spelt.
        "00000000-0000-0000-0000-000000000000",
        "FFFFFFFF-FFFF-FFFF-FFFF-FFFFFFFFFFFF",
        " {ffffffff-FFFF-ffff-FFFF-ffffffffffff} ",
        "{03000200-0400-0500-0006-000700080009}",
        // Nothing.
        "",
        " \t ",
        "{}",
        // Not a UUID.
        "not a uuid",
        "unknown",
        "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a1",
        "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13-0",
        "7d3a9c1e5-b2f-4e8a-9c61-0f2b8d4e6a13",
        "7d3a9c1g-5b2f-4e8a-9c61-0f2b8d4e6a13",
        "7d3a9c1e_5b2f_4e8a_9c61_0f2b8d4e6a13",
        "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a1\u{ff13}",
        // Spellings a UUID parser takes but firmware does not report, which may have been cut or
        // mangled on the way: only the 8-4-4-4-12 form, in at most one pair of braces, is taken.
        "7D3A9C1E5B2F4E8A9C610F2B8D4E6A13",
        "urn:uuid:7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13",
        "{7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13",
        "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13}",
        "{{7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13}}",
        "{ 7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13 }",
        "(7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13)",
    ] {
        // On an asset that has one, so that the value is seen to be stored as none, not ignored.
        let (status, json) = watchtower
            .call(
                "POST",
                "/api/addon/assets",
                Some(supplied(
                    brightfield,
                    "host-1042",
                    json!({"hardware_uuid": PC_UUID}),
                )),
            )
            .await;
        assert!(status.is_success(), "{json}");
        let (status, json) = watchtower
            .call(
                "POST",
                "/api/addon/assets",
                Some(supplied(
                    brightfield,
                    "host-1042",
                    json!({"hardware_uuid": sent}),
                )),
            )
            .await;
        assert_eq!(
            (status, &json["hardware_uuid"]),
            (StatusCode::OK, &Value::Null),
            "{sent:?}: {json}"
        );
    }
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(
        shown
            .as_array()
            .unwrap()
            .iter()
            .map(|a| (a["name"].as_str().unwrap(), &a["hardware_uuid"]))
            .collect::<Vec<_>>(),
        [("PC-0042", &Value::Null), ("PC-0042", &Value::Null)],
        "{shown}"
    );

    // A value that is not text at all is a request the add-on got wrong, refused as one with a
    // serial number that is not text is, and the asset keeps what it had.
    let (status, json) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(supplied(
                brightfield,
                "host-1042",
                json!({"hardware_uuid": PC_UUID}),
            )),
        )
        .await;
    assert_eq!(
        (status, &json["hardware_uuid"]),
        (StatusCode::OK, &json!(PC_UUID)),
        "{json}"
    );
    let (serial_status, _) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(supplied(
                brightfield,
                "host-1042",
                json!({"serial_number": 42}),
            )),
        )
        .await;
    let (status, json) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(supplied(
                brightfield,
                "host-1042",
                json!({"hardware_uuid": 42}),
            )),
        )
        .await;
    assert!(status.is_client_error(), "{json}");
    assert_eq!(status, serial_status, "{json}");
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert!(
        shown
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["hardware_uuid"] == PC_UUID),
        "{shown}"
    );
}

/// The SDK's call reaches the core: the catalog round passes the hardware UUID through as the
/// add-on's system gives it, and the core keeps it in its own form, or none for a placeholder;
/// each round updates it, as the serial number, and an asset supplied without one has none.
#[sqlx::test]
async fn an_addon_built_on_the_sdk_supplies_hardware_uuids_and_reads_back_what_the_core_kept(
    db: PgPool,
) {
    use hd_addon_sdk::Client as Sdk;
    use hd_addon_sdk::api::{Customer, SuppliedAsset, SuppliedDetails};
    use hd_addon_sdk::catalog::{Round, Summary};
    use hd_addon_sdk::conflicts::{English, Gender, Italian, Noun, Terms};
    use uuid::Uuid;

    /// A monitoring tool's hosts in host groups.
    const HOSTS: Terms = Terms {
        english: English {
            thing: "host",
            things: "hosts",
            name: "host group",
            names: "host groups",
            names_again: "groups",
        },
        italian: Italian {
            the_thing: Noun {
                with_article: "L'host",
                gender: Gender::Masculine,
            },
            things: "host",
            the_name: Noun {
                with_article: "Il gruppo di host",
                gender: Gender::Masculine,
            },
            names: "gruppi di host",
            in_the_names_again: "nei gruppi",
        },
    };

    /// A laptop of `customer` the add-on knows by `reference`, with that hardware UUID.
    fn laptop(reference: &str, customer: Uuid, hardware_uuid: Option<&str>) -> SuppliedAsset {
        SuppliedAsset {
            reference: reference.to_owned(),
            customer_id: customer,
            details: SuppliedDetails {
                kind: "Laptop".into(),
                name: format!("PC-{reference}"),
                serial_number: Some(format!("SN-{reference}")),
                hardware_uuid: hardware_uuid.map(String::from),
                site: None,
            },
        }
    }

    async fn round(sdk: &Sdk, customers: &[Customer], assets: Vec<SuppliedAsset>) -> Summary {
        Round {
            addon: "watchtower",
            customers,
            assets,
            in_conflict: &|_| false,
            unseen: &[],
            terms: &HOSTS,
            conflicts: vec![],
        }
        .run(sdk)
        .await
        .unwrap()
    }

    /// The name, serial number and hardware UUID of each asset of `customer`, as the add-on reads
    /// them, by name.
    async fn kept(sdk: &Sdk, customer: Uuid) -> Vec<(String, Option<String>, Option<String>)> {
        let mut read: Vec<_> = sdk
            .customer_assets(customer)
            .await
            .unwrap()
            .into_iter()
            .map(|a| (a.name, a.serial_number, a.hardware_uuid))
            .collect();
        read.sort();
        read
    }

    fn row(name: &str, hardware_uuid: Option<&str>) -> (String, Option<String>, Option<String>) {
        (
            format!("PC-{name}"),
            Some(format!("SN-{name}")),
            hardware_uuid.map(String::from),
        )
    }

    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let scopes = [DIRECTORY_READ, CATALOG_WRITE, CONFLICTS_WRITE].map(String::from);
    let registered = crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &[], &scopes)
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
    let customers = sdk.customers().await.unwrap();

    let first = round(
        &sdk,
        &customers,
        vec![
            laptop(
                "1042",
                brightfield,
                Some(" {7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13} "),
            ),
            laptop(
                "1043",
                brightfield,
                Some("00000000-0000-0000-0000-000000000000"),
            ),
            laptop("1044", brightfield, None),
        ],
    )
    .await;
    assert_eq!((first.created, first.refused.len()), (3, 0), "{first:?}");
    assert_eq!(
        kept(&sdk, brightfield).await,
        [
            row("1042", Some(PC_UUID)),
            row("1043", None),
            row("1044", None)
        ]
    );

    // PC-1042's motherboard is replaced, and PC-1043's source reads its real UUID at last.
    let second = round(
        &sdk,
        &customers,
        vec![
            laptop(
                "1042",
                brightfield,
                Some("2B6F0D48-91C3-4A7E-B5D2-6E8F1A3C9B07"),
            ),
            laptop("1043", brightfield, Some(PC_UUID)),
            laptop("1044", brightfield, None),
        ],
    )
    .await;
    assert_eq!((second.updated, second.refused.len()), (3, 0), "{second:?}");
    assert_eq!(
        kept(&sdk, brightfield).await,
        [
            row("1042", Some(NEW_BOARD_UUID)),
            row("1043", Some(PC_UUID)),
            row("1044", None)
        ]
    );

    // The source no longer reads them: left out, they are cleared.
    let third = round(
        &sdk,
        &customers,
        ["1042", "1043", "1044"]
            .map(|reference| laptop(reference, brightfield, None))
            .into(),
    )
    .await;
    assert_eq!((third.updated, third.refused.len()), (3, 0), "{third:?}");
    assert_eq!(
        kept(&sdk, brightfield).await,
        [row("1042", None), row("1043", None), row("1044", None)]
    );

    // Updating the asset by its id sends it the same way.
    let id = sdk
        .customer_assets(brightfield)
        .await
        .unwrap()
        .into_iter()
        .find(|a| a.name == "PC-1042")
        .unwrap()
        .id;
    let updated = sdk
        .update_asset(
            id,
            &laptop(
                "1042",
                brightfield,
                Some("{2B6F0D48-91C3-4A7E-B5D2-6E8F1A3C9B07}"),
            )
            .details,
        )
        .await
        .unwrap();
    assert_eq!(updated.hardware_uuid.as_deref(), Some(NEW_BOARD_UUID));
}

/// Brightfield's server SRV-01, whose source netscope supplies it with `hardware_uuid`, and
/// watchtower, linked to it as `host-1042` by accepting the link proposal its supply without a
/// hardware UUID got. Returns watchtower and the asset's id.
async fn linked_server(
    db: &PgPool,
    api: &Client,
    customer: uuid::Uuid,
    hardware_uuid: Value,
) -> (Client, String) {
    testing::asset_kind(db, "Server").await;
    let netscope = addon(db, api, "netscope", &[CATALOG_WRITE]).await;
    let watchtower = addon(db, api, "watchtower", &[CATALOG_WRITE]).await;
    let (status, srv) = netscope
        .call(
            "POST",
            "/api/addon/assets",
            Some(
                json!({"reference": "n-1", "customer_id": customer, "kind": "Server",
                "name": "SRV-01", "hardware_uuid": hardware_uuid}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{srv}");
    let (status, proposed) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(server(customer, json!({}))),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{proposed}");
    let (status, json) = api
        .call(
            "POST",
            &format!(
                "/api/asset-link-proposals/{}/accept",
                proposed["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    (watchtower, srv["id"].as_str().unwrap().to_owned())
}

/// SRV-01 as watchtower supplies it with `host-1042`, with `extra` fields.
fn server(customer: impl serde::Serialize, extra: Value) -> Value {
    let mut asset = json!({"reference": "host-1042", "customer_id": customer, "kind": "Server",
        "name": "SRV-01"});
    asset
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    asset
}

/// A linked add-on changes nothing of the asset: a hardware UUID other than the asset's is
/// refused as another serial number is, while the same one, however spelt, changes nothing.
#[sqlx::test]
async fn a_linked_addon_supplying_another_hardware_uuid_is_refused(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (watchtower, srv) = linked_server(&db, &api, brightfield, json!(PC_UUID)).await;

    let (status, reached) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(server(
                brightfield,
                json!({"hardware_uuid": " {7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13} "}),
            )),
        )
        .await;
    assert_eq!(
        (status, &reached["id"], &reached["hardware_uuid"]),
        (StatusCode::OK, &json!(srv), &json!(PC_UUID)),
        "the same hardware UUID, however spelt: {reached}"
    );
    let refused = "The asset SRV-01 comes from the add-on netscope: watchtower is linked to it, \
                   and an add-on changes only the assets it is the source of.";
    for (method, uri, body) in [
        (
            "POST",
            "/api/addon/assets".to_owned(),
            server(brightfield, json!({"hardware_uuid": NEW_BOARD_UUID})),
        ),
        (
            "PUT",
            format!("/api/addon/assets/{srv}"),
            json!({"kind": "Server", "name": "SRV-01", "hardware_uuid": NEW_BOARD_UUID}),
        ),
    ] {
        let (status, json) = watchtower.call(method, &uri, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{method} {uri}: {json}");
        assert_eq!(json["error"], refused, "{method} {uri}");
    }
    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(shown[0]["hardware_uuid"], PC_UUID, "{shown}");
}

/// A linked add-on that sends no hardware UUID, as one written before there was any does, or
/// sends one where the asset has none, is not refused for it: two hardware UUIDs differ only when
/// both exist. What it sends changes nothing of the asset all the same.
#[sqlx::test]
async fn a_linked_addon_is_refused_for_a_hardware_uuid_only_when_both_exist_and_differ(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let (watchtower, srv) = linked_server(&db, &api, brightfield, json!(PC_UUID)).await;

    // A placeholder or a malformed value counts as none.
    for extra in [
        json!({}),
        json!({"hardware_uuid": null}),
        json!({"hardware_uuid": "00000000-0000-0000-0000-000000000000"}),
        json!({"hardware_uuid": "not a uuid"}),
    ] {
        let (status, reached) = watchtower
            .call(
                "POST",
                "/api/addon/assets",
                Some(server(brightfield, extra.clone())),
            )
            .await;
        assert_eq!(
            (status, &reached["hardware_uuid"]),
            (StatusCode::OK, &json!(PC_UUID)),
            "{extra}: {reached}"
        );
    }
    let (status, json) = watchtower
        .call(
            "PUT",
            &format!("/api/addon/assets/{srv}"),
            Some(json!({"kind": "Server", "name": "SRV-01"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");

    let shown = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(shown[0]["hardware_uuid"], PC_UUID, "{shown}");

    // Oakmont's server was entered by hand, and agents give no asset a hardware UUID: it has none
    // for good, and the add-on linked to it knows one.
    let by_hand = testing::asset(&db, oakmont, "Server", "SRV-01").await;
    let (status, proposed) = watchtower
        .call(
            "POST",
            "/api/addon/assets",
            Some(
                json!({"reference": "host-7", "customer_id": oakmont, "kind": "Server",
                "name": "SRV-01"}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{proposed}");
    let (status, json) = api
        .call(
            "POST",
            &format!(
                "/api/asset-link-proposals/{}/accept",
                proposed["id"].as_str().unwrap()
            ),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    for (method, uri, body) in [
        (
            "POST",
            "/api/addon/assets".to_owned(),
            json!({"reference": "host-7", "customer_id": oakmont, "kind": "Server",
                "name": "SRV-01", "hardware_uuid": NEW_BOARD_UUID}),
        ),
        (
            "PUT",
            format!("/api/addon/assets/{by_hand}"),
            json!({"kind": "Server", "name": "SRV-01", "hardware_uuid": NEW_BOARD_UUID}),
        ),
    ] {
        let (status, json) = watchtower.call(method, &uri, Some(body)).await;
        assert_eq!(
            (status, &json["hardware_uuid"]),
            (StatusCode::OK, &Value::Null),
            "{method} {uri}: {json}"
        );
    }
}
