//! The priority of a ticket opened by hand: given as it is opened, in the one request, by the agents
//! who may change it afterwards; normal when none is given.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// A ticket of `customer` opened by hand, asking for `priority`.
fn with_priority(customer: Uuid, priority: Value) -> Option<Value> {
    Some(json!({
        "customer_id": customer,
        "title": "VPN down",
        "requester_email": "new@brightfield.test",
        "priority": priority,
    }))
}

/// The ticket has the priority it is opened with, which is no change of it: its history has none.
/// Without one, or with null, it is normal.
#[sqlx::test]
async fn a_ticket_opened_by_hand_has_the_priority_given(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    let agent = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::OpenTickets, Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    testing::requester(&db, brightfield, "new@brightfield.test").await;

    let left_out = Some(json!({"customer_id": brightfield, "title": "VPN down"}));
    for (body, expected) in [
        (with_priority(brightfield, json!("urgent")), "urgent"),
        (with_priority(brightfield, json!("low")), "low"),
        (with_priority(brightfield, Value::Null), "normal"),
        (left_out, "normal"),
    ] {
        let (status, json) = agent.call("POST", "/api/tickets", body).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
        let number = &json["number"];
        let ticket = agent.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(ticket["priority"], expected);
        let history = agent.get(&format!("/api/tickets/{number}/history")).await;
        assert_eq!(history, json!([]), "{expected}");
    }
}

/// A customer outside the agent's customer access is not found before the role is looked at: the
/// answer is that for a customer that does not exist, whatever priority is asked for.
#[sqlx::test]
async fn a_customer_outside_the_access_is_not_found_whatever_the_priority(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let limited = agent_with(
        &db,
        "olivia@northgate.test",
        &[Permission::OpenTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let mut refusals = vec![];
    for customer in [oakmont, Uuid::new_v4()] {
        let body = with_priority(customer, json!("high"));
        refusals.push(limited.call("POST", "/api/tickets", body).await);
    }
    assert_eq!(refusals[0].0, StatusCode::NOT_FOUND, "{}", refusals[0].1);
    assert_eq!(refusals[0], refusals[1]);
}

/// Setting a priority is working on tickets (ADR 0007), as it is afterwards: an agent whose role
/// allows opening them and no more is refused another than normal, which is what a ticket has
/// without asking. Nothing is left of a ticket refused, not even the requester it would have
/// registered.
#[sqlx::test]
async fn a_priority_given_on_opening_needs_the_permission_to_work_tickets(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let opener = agent_with(
        &db,
        "olivia@northgate.test",
        &[Permission::OpenTickets],
        &CustomerAccess::All,
    )
    .await;

    for (priority, status) in [
        ("high", StatusCode::FORBIDDEN),
        ("low", StatusCode::FORBIDDEN),
        ("at once", StatusCode::UNPROCESSABLE_ENTITY),
    ] {
        let body = with_priority(brightfield, json!(priority));
        let refused = opener.call("POST", "/api/tickets", body).await;
        assert_eq!(refused.0, status, "{priority}: {}", refused.1);
    }
    assert_eq!(admin.get("/api/tickets?state=open").await, json!([]));
    let customer = admin.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(customer["requester_list"], json!([]));

    let normal = with_priority(brightfield, json!("normal"));
    let (status, json) = opener.call("POST", "/api/tickets", normal).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}
