//! A ticket opened by hand on an asset, as from the asset's page: it is opened with the asset
//! linked, in one request that opening tickets allows, or not at all; an asset of a customer
//! outside the agent's customer access is not found, as one that does not exist.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield, whose requester Ada holds a laptop, with a printer nobody holds and a spare
/// computer it retired; Oakmont with a computer; and Harborview, offboarded with its scanner. An
/// agent with access to all customers whose role allows opening tickets and nothing else.
struct Catalog {
    brightfield: Uuid,
    oakmont: Uuid,
    harborview: Uuid,
    ada: Uuid,
    laptop: Uuid,
    printer: Uuid,
    spare: Uuid,
    oakmont_pc: Uuid,
    scanner: Uuid,
    opener: Client,
}

async fn catalog(db: &PgPool) -> Catalog {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let harborview = testing::customer(db, "Harborview").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let laptop = testing::held_asset(db, brightfield, "Laptop", "NB-BF-01", ada).await;
    let printer = testing::asset(db, brightfield, "Printer", "PRN-BF-01").await;
    let spare = testing::asset(db, brightfield, "Computer", "PC-BF-02").await;
    crate::catalog::retire_asset(db, spare).await.unwrap();
    let oakmont_pc = testing::asset(db, oakmont, "Computer", "PC-OM-01").await;
    let scanner = testing::asset(db, harborview, "Scanner", "SCN-HV-01").await;
    crate::customers::offboard(db, harborview).await.unwrap();
    let opener = agent_with(
        db,
        "olivia@northgate.test",
        &[Permission::OpenTickets],
        &CustomerAccess::All,
    )
    .await;
    Catalog {
        brightfield,
        oakmont,
        harborview,
        ada,
        laptop,
        printer,
        spare,
        oakmont_pc,
        scanner,
        opener,
    }
}

/// A ticket of `customer` on `asset`, with the requester at `requester` when there is one.
fn on_asset(customer: Uuid, asset: Uuid, requester: Option<&str>) -> Option<Value> {
    Some(json!({
        "customer_id": customer,
        "title": "Does not start",
        "requester_email": requester,
        "asset_ids": [asset],
    }))
}

/// How many tickets the customer has that are not closed, as the opener reads them.
async fn tickets_of(api: &Client, customer: Uuid) -> usize {
    api.get(&format!("/api/tickets?customer={customer}"))
        .await
        .as_array()
        .unwrap()
        .len()
}

/// Opened on Ada's laptop, the ticket links it and has Ada as its requester; opened on the printer,
/// which nobody holds, it links it without a requester. Opening tickets is enough to link the asset
/// it is opened on: working on tickets, which linking one afterwards needs, is not.
#[sqlx::test]
async fn a_ticket_opened_on_an_asset_links_it_with_the_requester_given(db: PgPool) {
    let c = catalog(&db).await;

    let (status, json) = c
        .opener
        .call(
            "POST",
            "/api/tickets",
            on_asset(c.brightfield, c.laptop, Some("ada@brightfield.test")),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let ticket = c
        .opener
        .get(&format!("/api/tickets/{}", json["number"]))
        .await;
    assert_eq!(ticket["requester"]["id"], json!(c.ada));
    assert_eq!(
        ticket["assets"],
        json!([{"id": c.laptop, "kind": "Laptop", "name": "NB-BF-01"}])
    );

    let (status, json) = c
        .opener
        .call(
            "POST",
            "/api/tickets",
            on_asset(c.brightfield, c.printer, None),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let ticket = c
        .opener
        .get(&format!("/api/tickets/{}", json["number"]))
        .await;
    assert_eq!(ticket["requester"], Value::Null);
    assert_eq!(
        ticket["assets"],
        json!([{"id": c.printer, "kind": "Printer", "name": "PRN-BF-01"}])
    );
}

/// A ticket whose asset cannot be linked, or whose requester cannot be given it, is not opened at
/// all: a retired asset, an asset of another customer, an offboarded customer's, a requester who
/// has departed since the page was read.
#[sqlx::test]
async fn a_ticket_on_an_asset_it_cannot_link_is_not_opened(db: PgPool) {
    let c = catalog(&db).await;
    let refused = async |body: Option<Value>, error: &str| {
        assert_eq!(
            c.opener.call("POST", "/api/tickets", body).await,
            (StatusCode::CONFLICT, json!({"error": error}))
        );
    };

    refused(
        on_asset(c.brightfield, c.spare, None),
        "The asset PC-BF-02 is retired.",
    )
    .await;
    refused(
        on_asset(c.brightfield, c.oakmont_pc, None),
        "The asset PC-OM-01 belongs to another customer than Brightfield.",
    )
    .await;
    refused(
        on_asset(c.harborview, c.scanner, None),
        "The customer is offboarded and gets no new tickets.",
    )
    .await;
    crate::requesters::depart(&db, c.ada).await.unwrap();
    refused(
        on_asset(c.brightfield, c.laptop, Some("ada@brightfield.test")),
        "The address ada@brightfield.test belongs to a requester who has departed from \
         Brightfield: bring them back from their page instead.",
    )
    .await;

    assert_eq!(tickets_of(&c.opener, c.brightfield).await, 0);
    assert_eq!(tickets_of(&c.opener, c.oakmont).await, 0);
    assert_eq!(tickets_of(&c.opener, c.harborview).await, 0);
}

/// For an agent limited to Brightfield, Oakmont's computer is not found, as an asset that does not
/// exist, and nothing is opened; an agent whose role does not allow opening tickets is refused
/// before the asset is looked at.
#[sqlx::test]
async fn an_asset_outside_the_access_is_not_found_when_a_ticket_is_opened_on_it(db: PgPool) {
    let c = catalog(&db).await;
    let only_brightfield = CustomerAccess::Only(vec![c.brightfield]);
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::OpenTickets],
        &only_brightfield,
    )
    .await;
    let limited_without_permissions =
        agent_with(&db, "luca@northgate.test", &[], &only_brightfield).await;

    let (status, json) = limited
        .call(
            "POST",
            "/api/tickets",
            on_asset(c.brightfield, c.oakmont_pc, None),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    assert_eq!(
        (status, json),
        limited
            .call(
                "POST",
                "/api/tickets",
                on_asset(c.brightfield, Uuid::new_v4(), None),
            )
            .await
    );
    for asset in [c.laptop, c.oakmont_pc] {
        let (status, json) = limited_without_permissions
            .call("POST", "/api/tickets", on_asset(c.brightfield, asset, None))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{json}");
    }
    assert_eq!(tickets_of(&c.opener, c.brightfield).await, 0);
    assert_eq!(tickets_of(&c.opener, c.oakmont).await, 0);
}

/// A ticket of `customer` on `assets`, without a requester.
fn on_assets(customer: Uuid, assets: &[Uuid]) -> Option<Value> {
    Some(json!({"customer_id": customer, "title": "Does not start", "asset_ids": assets}))
}

/// The same asset named twice is linked once; one asset that cannot be linked among others that
/// can refuses the whole ticket, and nothing is opened.
#[sqlx::test]
async fn the_assets_of_a_ticket_opened_by_hand_are_linked_together_or_not_at_all(db: PgPool) {
    let c = catalog(&db).await;

    let (status, json) = c
        .opener
        .call(
            "POST",
            "/api/tickets",
            on_assets(c.brightfield, &[c.printer, c.laptop, c.printer]),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let ticket = c
        .opener
        .get(&format!("/api/tickets/{}", json["number"]))
        .await;
    assert_eq!(
        ticket["assets"],
        json!([
            {"id": c.laptop, "kind": "Laptop", "name": "NB-BF-01"},
            {"id": c.printer, "kind": "Printer", "name": "PRN-BF-01"},
        ])
    );

    for (assets, status) in [
        (vec![c.printer, c.spare], StatusCode::CONFLICT),
        (vec![c.printer, Uuid::new_v4()], StatusCode::NOT_FOUND),
        (vec![c.laptop, c.oakmont_pc], StatusCode::CONFLICT),
    ] {
        let (refused, json) = c
            .opener
            .call("POST", "/api/tickets", on_assets(c.brightfield, &assets))
            .await;
        assert_eq!(refused, status, "{assets:?}: {json}");
    }
    assert_eq!(
        tickets_of(&c.opener, c.brightfield).await,
        1,
        "only the first"
    );
}

/// More assets than a ticket links as it is opened are refused as a malformed request, before any
/// of them is looked at, with what to do instead.
#[sqlx::test]
async fn a_ticket_is_opened_by_hand_with_at_most_100_assets(db: PgPool) {
    let c = catalog(&db).await;
    let too_many = vec![c.printer; 101];

    assert_eq!(
        c.opener
            .call("POST", "/api/tickets", on_assets(c.brightfield, &too_many))
            .await,
        (
            StatusCode::BAD_REQUEST,
            json!({"error": "A ticket links at most 100 assets as it is opened: open it with \
                             fewer, and link the others from the ticket."})
        )
    );
    assert_eq!(tickets_of(&c.opener, c.brightfield).await, 0);
    let (status, json) = c
        .opener
        .call(
            "POST",
            "/api/tickets",
            on_assets(c.brightfield, &too_many[..100]),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}
