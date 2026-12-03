//! Assignees within the customer access (ADR 0012): a ticket is assigned only to an agent with
//! access to its customer, and the choice of assignee offers only them.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// What assigning and moving tickets needs.
const DISPATCH: [Permission; 3] = [
    Permission::WorkTickets,
    Permission::AssignTickets,
    Permission::MoveTickets,
];

/// Brightfield and Oakmont with a ticket each, of Ada and of Otto. Lena, limited to Brightfield,
/// and Omar, with access to all customers, dispatch tickets; Bo is limited to Brightfield, Pia to
/// Oakmont, and Nadia has access to no customer.
struct Desk {
    /// Brightfield's ticket, of Ada.
    ada_ticket: i64,
    /// Oakmont's ticket, of Otto.
    otto_ticket: i64,
    lena: Client,
    omar: Client,
    bo: Uuid,
    pia: Uuid,
    nadia: Uuid,
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    let only = |customers: &[Uuid]| CustomerAccess::Only(customers.to_vec());
    Desk {
        ada_ticket: testing::ticket(db, brightfield, Some(ada), "<ada@brightfield.test>").await,
        otto_ticket: testing::ticket(db, oakmont, Some(otto), "<otto@oakmont.test>").await,
        lena: agent_with(db, "lena@northgate.test", &DISPATCH, &only(&[brightfield])).await,
        omar: agent_with(db, "omar@northgate.test", &DISPATCH, &CustomerAccess::All).await,
        bo: agent_with(db, "bo@northgate.test", &[], &only(&[brightfield]))
            .await
            .agent,
        pia: agent_with(db, "pia@northgate.test", &[], &only(&[oakmont]))
            .await
            .agent,
        nadia: agent_with(db, "nadia@northgate.test", &[], &only(&[]))
            .await
            .agent,
    }
}

async fn assign(api: &Client, number: i64, agent: Option<Uuid>) -> (StatusCode, Value) {
    api.call(
        "PUT",
        &format!("/api/tickets/{number}/assignee"),
        Some(json!({"agent_id": agent})),
    )
    .await
}

/// The ticket's assignee, as an agent with access to all customers reads it.
async fn assignee(d: &Desk, number: i64) -> Value {
    d.omar.get(&format!("/api/tickets/{number}")).await["assignee"]["id"].clone()
}

/// The answer to assigning a ticket to an agent without access to its customer.
fn no_access() -> (StatusCode, Value) {
    (
        StatusCode::CONFLICT,
        json!({"error": "The agent has no access to the ticket's customer: a ticket is assigned \
                         only to an agent with access to its customer."}),
    )
}

/// Assigning a ticket to an agent without access to its customer is refused, for an agent limited
/// to that customer as for one with access to all customers, with an answer that names no
/// customer; agents with access to it, to all customers or to a list holding it, are assigned.
#[sqlx::test]
async fn a_ticket_is_assigned_only_to_an_agent_with_access_to_its_customer(db: PgPool) {
    let d = desk(&db).await;
    for api in [&d.lena, &d.omar] {
        for outside in [d.pia, d.nadia] {
            assert_eq!(assign(api, d.ada_ticket, Some(outside)).await, no_access());
            assert_eq!(assignee(&d, d.ada_ticket).await, Value::Null);
        }
    }
    assert_eq!(
        assign(&d.omar, d.otto_ticket, Some(d.lena.agent)).await,
        no_access()
    );
    assert_eq!(
        assign(&d.omar, d.otto_ticket, Some(d.bo)).await,
        no_access()
    );

    for (api, within) in [
        (&d.lena, d.bo),
        (&d.lena, d.omar.agent),
        (&d.lena, d.lena.agent),
        (&d.omar, d.bo),
        (&d.omar, d.lena.agent),
    ] {
        let (status, json) = assign(api, d.ada_ticket, Some(within)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(assignee(&d, d.ada_ticket).await, json!(within));
    }
    let (status, json) = assign(&d.omar, d.otto_ticket, Some(d.pia)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(assignee(&d, d.otto_ticket).await, json!(d.pia));
}

/// The names of the agents in a list of agents, in its order.
fn names(agents: &Value) -> Vec<&str> {
    agents
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect()
}

/// The choice of assignee of a ticket offers the active agents with access to its customer, the
/// Administrator and those with access to all customers included, by name; a ticket outside the
/// access is not found as one that does not exist, and so is a ticket that does not exist for an
/// agent with access to all customers.
#[sqlx::test]
async fn the_choice_of_assignee_offers_the_agents_with_access_to_the_ticket_s_customer(db: PgPool) {
    let d = desk(&db).await;
    let admin = Client::new(&db).await;
    let dora = agent_with(&db, "dora@northgate.test", &[], &CustomerAccess::All).await;
    crate::agents::deactivate(&db, &crate::roles::Grant::command_line(), dora.agent)
        .await
        .unwrap();
    let choice = |number: i64| format!("/api/tickets/{number}/assignable-agents");

    for api in [&d.lena, &d.omar, &admin] {
        let offered = api.get(&choice(d.ada_ticket)).await;
        assert_eq!(names(&offered), ["bo", "lena", "marco", "omar"]);
        assert_eq!(
            offered[0],
            json!({"id": d.bo, "name": "bo", "email": "bo@northgate.test"})
        );
    }
    for api in [&d.omar, &admin] {
        assert_eq!(
            names(&api.get(&choice(d.otto_ticket)).await),
            ["marco", "omar", "pia"]
        );
    }

    let missing = d.lena.call("GET", &choice(999_999), None).await;
    assert_eq!(missing.0, StatusCode::NOT_FOUND, "{missing:?}");
    assert_eq!(
        d.lena.call("GET", &choice(d.otto_ticket), None).await,
        missing
    );
    assert_eq!(d.omar.call("GET", &choice(999_999), None).await, missing);
}

/// The filter "assigned to" keeps listing every active agent, for a limited agent too, so that
/// they can find who works on their customers' tickets.
#[sqlx::test]
async fn every_active_agent_is_listed_for_the_filter_assigned_to(db: PgPool) {
    let d = desk(&db).await;
    for api in [&d.lena, &d.omar] {
        assert_eq!(
            names(&api.get("/api/agents").await),
            ["bo", "lena", "nadia", "omar", "pia"]
        );
    }
}
