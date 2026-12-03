//! The SDK's catalog round (`hd_addon_sdk::catalog::Round`) against the real core, served on a
//! local port: what an add-on built on the SDK supplies is what the core keeps and answers.

use hd_addon_sdk::api::{SuppliedAsset, SuppliedDetails};
use hd_addon_sdk::catalog::Round;
use hd_addon_sdk::conflicts::{English, Gender, Italian, Noun, Terms};
use sqlx::PgPool;
use uuid::Uuid;

use crate::addons::{CATALOG_WRITE, CONFLICTS_WRITE, DIRECTORY_READ};
use crate::testing;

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

/// Serves the core and answers a client of it with the token of a new add-on called `name`
/// that has the scopes of the catalog round.
async fn sdk_addon(db: &PgPool, name: &str) -> hd_addon_sdk::Client {
    let scopes = [DIRECTORY_READ, CATALOG_WRITE, CONFLICTS_WRITE].map(String::from);
    let registered = crate::addons::register(db, name, "http://127.0.0.1:9", &[], &scopes)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = crate::http::router(crate::http::AppState::for_tests(db));
    tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
    });
    hd_addon_sdk::Client::new(&url, &registered.token).unwrap()
}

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

/// The SDK passes the hardware UUID through as the add-on wrote it, and the core keeps it in its
/// own form, or none for a placeholder; an asset supplied without one has none, as before.
#[sqlx::test]
async fn the_round_supplies_hardware_uuids_and_reads_back_what_the_core_kept(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::asset_kind(&db, "Laptop").await;
    let sdk = sdk_addon(&db, "watchtower").await;
    let customers = sdk.customers().await.unwrap();

    let summary = Round {
        addon: "watchtower",
        customers: &customers,
        assets: vec![
            laptop(
                "1042",
                brightfield,
                Some(" {4C1E8A2D-6F3B-4D9A-A7C5-2E0B9F1D3A68} "),
            ),
            laptop(
                "1043",
                brightfield,
                Some("00000000-0000-0000-0000-000000000000"),
            ),
            laptop("1044", brightfield, None),
        ],
        in_conflict: &|_| false,
        unseen: &[],
        terms: &HOSTS,
        conflicts: vec![],
    }
    .run(&sdk)
    .await
    .unwrap();
    assert_eq!(
        (summary.created, summary.refused.len()),
        (3, 0),
        "{summary:?}"
    );

    let mut read = sdk.customer_assets(brightfield).await.unwrap();
    read.sort_by(|a, b| a.name.cmp(&b.name));
    let kept: Vec<_> = read
        .iter()
        .map(|a| {
            (
                a.name.as_str(),
                a.serial_number.as_deref(),
                a.hardware_uuid.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        kept,
        [
            (
                "PC-1042",
                Some("SN-1042"),
                Some("4c1e8a2d-6f3b-4d9a-a7c5-2e0b9f1d3a68")
            ),
            ("PC-1043", Some("SN-1043"), None),
            ("PC-1044", Some("SN-1044"), None),
        ]
    );
}
