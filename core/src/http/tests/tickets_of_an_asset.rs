//! The tickets of an asset: the ticket list's `asset` filter, which combines with the others and
//! stays within the agent's customer access (ADR 0012), and the number of an asset's tickets that
//! are not closed, which every read of assets carries for the asset list's column.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with, numbers};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield's laptop and printer and Oakmont's computer, each on tickets an Administrator
/// opened on them:
///
/// | Ticket        | Customer    | Assets            | State    |
/// |---------------|-------------|-------------------|----------|
/// | `laptop`      | Brightfield | laptop            | open     |
/// | `both`        | Brightfield | laptop, printer   | waiting  |
/// | `printer`     | Brightfield | printer           | resolved |
/// | `closed`      | Brightfield | laptop            | closed   |
/// | `no_asset`    | Brightfield |                   | open     |
/// | `oakmont`     | Oakmont     | computer          | open     |
///
/// and an agent limited to Brightfield.
struct AssetTickets {
    admin: Client,
    limited: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    laptop: Uuid,
    printer: Uuid,
    oakmont_computer: Uuid,
    laptop_ticket: i64,
    both: i64,
    printer_ticket: i64,
    closed: i64,
    oakmont_ticket: i64,
}

/// Opens a ticket of `customer` titled `title` on `assets` as `agent`, answering its number.
async fn open(agent: &Client, customer: Uuid, title: &str, assets: &[Uuid]) -> i64 {
    let (status, json) = agent
        .call(
            "POST",
            "/api/tickets",
            Some(json!({"customer_id": customer, "title": title, "asset_ids": assets})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["number"].as_i64().unwrap()
}

/// Moves the ticket to `state` as `agent`.
async fn set_state(agent: &Client, number: i64, state: &str) {
    let (status, json) = agent
        .call(
            "PUT",
            &format!("/api/tickets/{number}/state"),
            Some(super::state_change(state)),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

async fn asset_tickets(db: &PgPool) -> AssetTickets {
    let admin = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let laptop = testing::asset(db, brightfield, "Laptop", "LT-BF-01").await;
    let printer = testing::asset(db, brightfield, "Printer", "PR-BF-01").await;
    let oakmont_computer = testing::asset(db, oakmont, "Desktop", "PC-OM-01").await;

    let laptop_ticket = open(&admin, brightfield, "Laptop does not start", &[laptop]).await;
    let both = open(
        &admin,
        brightfield,
        "Cannot print from the laptop",
        &[laptop, printer],
    )
    .await;
    set_state(&admin, both, "waiting").await;
    let printer_ticket = open(&admin, brightfield, "Printer jams", &[printer]).await;
    set_state(&admin, printer_ticket, "resolved").await;
    let closed = open(&admin, brightfield, "Laptop battery", &[laptop]).await;
    set_state(&admin, closed, "closed").await;
    open(&admin, brightfield, "New mailbox", &[]).await;
    let oakmont_ticket = open(&admin, oakmont, "Computer is slow", &[oakmont_computer]).await;

    let limited = agent_with(
        db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    AssetTickets {
        admin,
        limited,
        brightfield,
        oakmont,
        laptop,
        printer,
        oakmont_computer,
        laptop_ticket,
        both,
        printer_ticket,
        closed,
        oakmont_ticket,
    }
}

/// The numbers of the tickets `agent` lists with the query `query`, in ascending order.
async fn listed(agent: &Client, query: &str) -> Vec<i64> {
    numbers(&agent.get(&format!("/api/tickets?{query}")).await)
}

/// The asset filter lists the tickets linking the asset, whatever else they link, closed ones
/// included unless the state filter leaves them out; it combines with the state, the customer
/// and the search as the other filters do.
#[sqlx::test]
async fn the_asset_filter_lists_the_tickets_linking_the_asset_with_the_other_filters(db: PgPool) {
    let t = asset_tickets(&db).await;
    let (laptop, printer) = (t.laptop, t.printer);

    assert_eq!(
        listed(&t.admin, &format!("asset={laptop}")).await,
        [t.laptop_ticket, t.both, t.closed]
    );
    assert_eq!(
        listed(&t.admin, &format!("asset={printer}")).await,
        [t.both, t.printer_ticket]
    );
    assert_eq!(
        listed(
            &t.admin,
            &format!("asset={laptop}&state=open,waiting,resolved")
        )
        .await,
        [t.laptop_ticket, t.both]
    );
    assert_eq!(
        listed(&t.admin, &format!("asset={laptop}&state=closed")).await,
        [t.closed]
    );
    assert_eq!(
        listed(&t.admin, &format!("asset={printer}&q=jams")).await,
        [t.printer_ticket]
    );
    assert_eq!(
        listed(
            &t.admin,
            &format!("asset={laptop}&customer={}", t.brightfield)
        )
        .await,
        [t.laptop_ticket, t.both, t.closed]
    );
    assert_eq!(
        listed(&t.admin, &format!("asset={laptop}&customer={}", t.oakmont)).await,
        Vec::<i64>::new()
    );
    // An asset that does not exist is on no ticket; an asset filter that is not an id is refused,
    // as the other filters' are.
    assert_eq!(
        listed(&t.admin, &format!("asset={}", Uuid::new_v4())).await,
        Vec::<i64>::new()
    );
    let (status, json) = t.admin.call("GET", "/api/tickets?asset=laptop", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{json}");
}

/// For an agent limited to Brightfield, an Oakmont asset is on no ticket, as one that does not
/// exist, while an agent with access to all customers finds its ticket; Brightfield's assets list
/// their tickets for both.
#[sqlx::test]
async fn the_asset_filter_stays_within_the_customer_access(db: PgPool) {
    let t = asset_tickets(&db).await;
    let oakmont_computer = format!("asset={}", t.oakmont_computer);

    assert_eq!(
        listed(&t.limited, &oakmont_computer).await,
        Vec::<i64>::new()
    );
    assert_eq!(
        listed(
            &t.limited,
            &format!("{oakmont_computer}&customer={}", t.oakmont)
        )
        .await,
        Vec::<i64>::new()
    );
    assert_eq!(
        listed(&t.admin, &oakmont_computer).await,
        [t.oakmont_ticket]
    );
    assert_eq!(
        listed(&t.limited, &format!("asset={}", t.laptop)).await,
        [t.laptop_ticket, t.both, t.closed]
    );
}

/// A retired asset stays on the tickets that link it: the asset filter still lists them, and the
/// asset, read alone or with the retired assets, still counts those that are not closed.
#[sqlx::test]
async fn a_retired_asset_keeps_its_tickets_and_their_count(db: PgPool) {
    let t = asset_tickets(&db).await;
    let (status, json) = t
        .admin
        .call("POST", &format!("/api/assets/{}/retire", t.printer), None)
        .await;
    assert!(status.is_success(), "{status} {json}");

    for agent in [&t.admin, &t.limited] {
        assert_eq!(
            listed(agent, &format!("asset={}", t.printer)).await,
            [t.both, t.printer_ticket]
        );
        let printer = agent.get(&format!("/api/assets/{}", t.printer)).await;
        assert!(printer["retired_at"].is_string(), "{printer}");
        assert_eq!(printer["active_tickets"], json!(2), "{printer}");
        let with_retired = agent.get("/api/assets?include_retired=true").await;
        assert_eq!(active_tickets_of(&with_retired, "PR-BF-01"), json!(2));
    }
}

/// The `active_tickets` of the asset named `name` in a list of assets.
fn active_tickets_of(list: &Value, name: &str) -> Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == name)
        .unwrap_or_else(|| panic!("{name} is not in {list}"))["active_tickets"]
        .clone()
}

/// Every read of assets gives the number of the asset's tickets that are not closed: open, waiting
/// and resolved ones, not the closed. A limited agent reads the same numbers for the assets of
/// their customers, and none of another customer's.
#[sqlx::test]
async fn the_reads_of_assets_count_their_tickets_that_are_not_closed(db: PgPool) {
    let t = asset_tickets(&db).await;
    let tablet = testing::asset(&db, t.brightfield, "Tablet", "TB-BF-01").await;

    for agent in [&t.admin, &t.limited] {
        let list = agent.get("/api/assets").await;
        assert_eq!(active_tickets_of(&list, "LT-BF-01"), json!(2), "{list}");
        assert_eq!(active_tickets_of(&list, "PR-BF-01"), json!(2), "{list}");
        assert_eq!(active_tickets_of(&list, "TB-BF-01"), json!(0), "{list}");

        let laptop = agent.get(&format!("/api/assets/{}", t.laptop)).await;
        assert_eq!(laptop["active_tickets"], json!(2), "{laptop}");
        let tablet = agent.get(&format!("/api/assets/{tablet}")).await;
        assert_eq!(tablet["active_tickets"], json!(0), "{tablet}");

        let of_customer = agent
            .get(&format!("/api/customers/{}/assets", t.brightfield))
            .await;
        assert_eq!(active_tickets_of(&of_customer, "LT-BF-01"), json!(2));
        assert_eq!(active_tickets_of(&of_customer, "PR-BF-01"), json!(2));
    }

    let everything = t.admin.get("/api/assets").await;
    assert_eq!(active_tickets_of(&everything, "PC-OM-01"), json!(1));
    let limited = t.limited.get("/api/assets").await;
    assert!(
        limited
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["customer_id"] == json!(t.brightfield)),
        "{limited}"
    );
    let (status, _) = t
        .limited
        .call("GET", &format!("/api/assets/{}", t.oakmont_computer), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
