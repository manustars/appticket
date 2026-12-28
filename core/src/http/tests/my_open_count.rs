//! How many Open tickets are assigned to the agent who asks (`GET /api/tickets/my-open-count`),
//! which the bench tells them: all of them, however many, within their customer access (ADR 0012).

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const MY_OPEN_COUNT: &str = "/api/tickets/my-open-count";

/// How many Open tickets of theirs the core counts for `agent`.
async fn count(agent: &Client) -> i64 {
    agent.get(MY_OPEN_COUNT).await["open"].as_i64().unwrap()
}

/// A ticket of `customer` that `desk` opens and gives to `agent`; its number.
async fn assigned(desk: &Client, agent: &Client, customer: Uuid) -> i64 {
    let body = json!({"customer_id": customer, "title": "Printer jams"});
    let opened = desk
        .does("POST", "/api/tickets", body, StatusCode::CREATED)
        .await;
    let number = opened["number"].as_i64().unwrap();
    let uri = format!("/api/tickets/{number}/assignee");
    let to = json!({"agent_id": agent.agent});
    desk.does("PUT", &uri, to, StatusCode::NO_CONTENT).await;
    number
}

#[sqlx::test]
async fn only_the_open_tickets_assigned_to_the_agent_count(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    let desk = Client::new(&db).await;
    let work = [Permission::WorkTickets];
    let ada = agent_with(&db, "ada@northgate.test", &work, &CustomerAccess::All).await;
    let omar = agent_with(&db, "omar@northgate.test", &work, &CustomerAccess::All).await;
    assert_eq!(count(&ada).await, 0);

    let first = assigned(&desk, &ada, brightfield).await;
    assigned(&desk, &ada, brightfield).await;
    assigned(&desk, &omar, brightfield).await;
    testing::ticket(&db, brightfield, None, "<nobody@example.com>").await;
    for state in ["waiting", "resolved", "closed"] {
        let number = assigned(&desk, &ada, brightfield).await;
        ada.moves(number, state).await;
    }
    assert_eq!(count(&ada).await, 2);
    assert_eq!(count(&omar).await, 1);

    ada.moves(first, "waiting").await;
    assert_eq!(count(&ada).await, 1);
}

/// The list ends at 200 tickets; the count does not.
#[sqlx::test]
async fn every_open_ticket_of_the_agent_counts_however_many(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = Client::new(&db).await;
    sqlx::query(
        "INSERT INTO tickets (id, origin, customer_id, title)
         SELECT gen_random_uuid(), 'agent', $1, 'Disk full' FROM generate_series(1, 201)",
    )
    .bind(brightfield)
    .execute(&db)
    .await
    .unwrap();
    testing::let_tickets_change_past_the_core(&db).await;
    sqlx::query("UPDATE tickets SET assignee_id = $1")
        .bind(ada.agent)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(count(&ada).await, 201);
}

/// A ticket stays assigned to an agent who loses its customer from their access: for them it does
/// not exist, so it does not count either.
#[sqlx::test]
async fn a_limited_agent_s_tickets_count_within_their_customer_access(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    for customer in [brightfield, oakmont, oakmont] {
        testing::ticket(
            &db,
            customer,
            None,
            &format!("<{}@example.com>", Uuid::new_v4()),
        )
        .await;
    }
    testing::let_tickets_change_past_the_core(&db).await;
    sqlx::query("UPDATE tickets SET assignee_id = $1")
        .bind(limited.agent)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(count(&limited).await, 1);
}

#[sqlx::test]
async fn nobody_signed_in_is_told_no_count(db: PgPool) {
    let nobody = Client {
        cookie: String::new(),
        ..Client::new(&db).await
    };
    let (status, _) = nobody.call("GET", MY_OPEN_COUNT, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
