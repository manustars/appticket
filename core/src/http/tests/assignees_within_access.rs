//! Assignees within the customer access (ADR 0012): a ticket is assigned only to an agent with
//! access to its customer, and the choice of assignee offers only them. A ticket moved to a
//! customer its assignee has no access to loses its assignee, and so do an agent's tickets of the
//! customers taken out of their access, unless they are closed; the filter "assigned to" keeps
//! every active agent.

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
/// Ines, limited to Brightfield and Oakmont, and Omar, with access to all customers, dispatch
/// tickets; Bo is limited to Brightfield, Pia to Oakmont, and Nadia has access to no customer.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    /// Brightfield's ticket, of Ada.
    ada_ticket: i64,
    /// Oakmont's ticket, of Otto.
    otto_ticket: i64,
    lena: Client,
    ines: Client,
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
        brightfield,
        oakmont,
        ada_ticket: testing::ticket(db, brightfield, Some(ada), "<ada@brightfield.test>").await,
        otto_ticket: testing::ticket(db, oakmont, Some(otto), "<otto@oakmont.test>").await,
        lena: agent_with(db, "lena@northgate.test", &DISPATCH, &only(&[brightfield])).await,
        ines: agent_with(
            db,
            "ines@northgate.test",
            &DISPATCH,
            &only(&[brightfield, oakmont]),
        )
        .await,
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
    crate::agents::deactivate(
        &db,
        &crate::clock::Clock::system(),
        &crate::roles::Grant::command_line(),
        None,
        dora.agent,
    )
    .await
    .unwrap();
    let choice = |number: i64| format!("/api/tickets/{number}/assignable-agents");

    for api in [&d.lena, &d.ines, &d.omar, &admin] {
        let offered = api.get(&choice(d.ada_ticket)).await;
        assert_eq!(names(&offered), ["bo", "ines", "lena", "marco", "omar"]);
        assert_eq!(
            offered[0],
            json!({"id": d.bo, "name": "bo", "email": "bo@northgate.test"})
        );
    }
    for api in [&d.ines, &d.omar, &admin] {
        assert_eq!(
            names(&api.get(&choice(d.otto_ticket)).await),
            ["ines", "marco", "omar", "pia"]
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
            ["bo", "ines", "lena", "nadia", "omar", "pia"]
        );
    }
}

/// Moves `number` to `customer` as `api`, with what happens to its requester; returns what the
/// move did.
async fn move_ticket(api: &Client, number: i64, customer: Uuid, requester: &str) -> Value {
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/tickets/{number}/customer"),
            Some(json!({"customer_id": customer, "requester": requester})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json
}

/// A new ticket of `customer`, of `requester` or without one, assigned to `agent`.
async fn assigned_ticket(
    db: &PgPool,
    d: &Desk,
    customer: Uuid,
    requester: Option<Uuid>,
    agent: Uuid,
) -> i64 {
    let number = testing::ticket(db, customer, requester, &format!("<{}>", Uuid::new_v4())).await;
    let (status, json) = assign(&d.omar, number, Some(agent)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    number
}

/// A ticket moved alone to a customer its assignee has no access to loses its assignee, whether an
/// agent limited to both customers or one with access to all customers moves it; an assignee with
/// access to the new customer, through a list or to all customers, keeps it.
#[sqlx::test]
async fn a_ticket_moved_to_a_customer_its_assignee_has_no_access_to_loses_its_assignee(db: PgPool) {
    let d = desk(&db).await;
    for mover in [&d.ines, &d.omar] {
        for (assigned, keeps) in [(d.bo, false), (d.ines.agent, true), (d.omar.agent, true)] {
            let number = assigned_ticket(&db, &d, d.brightfield, None, assigned).await;
            assert_eq!(
                move_ticket(mover, number, d.oakmont, "remove").await,
                json!({"moved": 1, "unlinked": 0})
            );
            let expected = if keeps { json!(assigned) } else { Value::Null };
            assert_eq!(
                assignee(&d, number).await,
                expected,
                "assigned to {assigned}"
            );
        }
    }
}

/// A new requester of Brightfield at `email` with three tickets: one assigned to Bo, one assigned
/// to Bo and closed, and one assigned to Omar; returns the requester and the tickets in this order.
async fn requester_with_tickets(db: &PgPool, d: &Desk, email: &str) -> (Uuid, [i64; 3]) {
    let requester = testing::requester(db, d.brightfield, email).await;
    let open = assigned_ticket(db, d, d.brightfield, Some(requester), d.bo).await;
    let closed = assigned_ticket(db, d, d.brightfield, Some(requester), d.bo).await;
    testing::set_state(db, closed, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    let omar_s = assigned_ticket(db, d, d.brightfield, Some(requester), d.omar.agent).await;
    (requester, [open, closed, omar_s])
}

/// A requester's tickets moved with them, from one of their tickets or from their page, by an
/// agent limited to both customers or by one with access to all customers, lose an assignee who
/// has no access to the new customer unless they are closed, since a closed ticket never changes;
/// an assignee with access to all customers stays.
#[sqlx::test]
async fn tickets_moved_with_their_requester_lose_an_assignee_without_access(db: PgPool) {
    let d = desk(&db).await;
    for (from_their_page, mover, email) in [
        (false, &d.ines, "eva@brightfield.test"),
        (false, &d.omar, "ugo@brightfield.test"),
        (true, &d.ines, "ivo@brightfield.test"),
        (true, &d.omar, "zoe@brightfield.test"),
    ] {
        let (requester, [open, closed, omar_s]) = requester_with_tickets(&db, &d, email).await;
        let moved = if from_their_page {
            let (status, json) = mover
                .call(
                    "POST",
                    &format!("/api/requesters/{requester}/move"),
                    Some(json!({"customer_id": d.oakmont})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{json}");
            json
        } else {
            move_ticket(mover, open, d.oakmont, "move").await
        };
        assert_eq!(moved, json!({"moved": 3, "unlinked": 0}), "{email}");
        assert_eq!(assignee(&d, open).await, Value::Null, "{email}");
        assert_eq!(assignee(&d, closed).await, json!(d.bo), "{email}");
        assert_eq!(assignee(&d, omar_s).await, json!(d.omar.agent), "{email}");
    }
}

/// Gives `agent` the customer access `access` as the Administrator `admin`; returns the answer.
async fn give(admin: &Client, agent: Uuid, access: Value) -> (StatusCode, Value) {
    admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{agent}/customer-access"),
            Some(access),
        )
        .await
}

/// A ticket of each customer assigned to `agent`, then one of Oakmont assigned to them and
/// resolved, and one assigned to them and closed; returns them in this order.
async fn tickets_of(db: &PgPool, d: &Desk, agent: Uuid) -> [i64; 4] {
    let brightfield_s = assigned_ticket(db, d, d.brightfield, None, agent).await;
    let oakmont_s = assigned_ticket(db, d, d.oakmont, None, agent).await;
    let resolved = assigned_ticket(db, d, d.oakmont, None, agent).await;
    testing::set_state(db, resolved, crate::tickets::TicketState::Resolved)
        .await
        .unwrap();
    let closed = assigned_ticket(db, d, d.oakmont, None, agent).await;
    testing::set_state(db, closed, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    [brightfield_s, oakmont_s, resolved, closed]
}

/// An agent narrowed from all customers, or from a list, to a smaller list loses the tickets of
/// the customers taken away that are not closed, and the answer says how many; their tickets of
/// the customers they keep, their closed tickets and the tickets of other agents keep their
/// assignee.
#[sqlx::test]
async fn narrowing_an_agent_s_customer_access_unassigns_their_tickets_of_the_customers_removed(
    db: PgPool,
) {
    let d = desk(&db).await;
    let admin = Client::new(&db).await;
    let vera = agent_with(&db, "vera@northgate.test", &[], &CustomerAccess::All)
        .await
        .agent;
    let pia_s = assigned_ticket(&db, &d, d.oakmont, None, d.pia).await;
    let to_brightfield = json!({"kind": "list", "customer_ids": [d.brightfield]});
    // Ines from Brightfield and Oakmont, then Vera from all customers.
    for narrowed in [d.ines.agent, vera] {
        let [brightfield_s, oakmont_s, resolved, closed] = tickets_of(&db, &d, narrowed).await;
        assert_eq!(
            give(&admin, narrowed, to_brightfield.clone()).await,
            (StatusCode::OK, json!({"unassigned": 2}))
        );
        assert_eq!(assignee(&d, brightfield_s).await, json!(narrowed));
        assert_eq!(assignee(&d, oakmont_s).await, Value::Null);
        assert_eq!(assignee(&d, resolved).await, Value::Null);
        assert_eq!(assignee(&d, closed).await, json!(narrowed));
        assert_eq!(assignee(&d, pia_s).await, json!(d.pia));
    }
}

/// An agent given access to no customer loses every ticket of theirs that is not closed, and an
/// agent whose access is widened, to a longer list or to all customers, loses none.
#[sqlx::test]
async fn an_empty_list_unassigns_every_open_ticket_and_widening_unassigns_none(db: PgPool) {
    let d = desk(&db).await;
    let admin = Client::new(&db).await;
    let pia_s = assigned_ticket(&db, &d, d.oakmont, None, d.pia).await;
    let bo_s = assigned_ticket(&db, &d, d.brightfield, None, d.bo).await;
    let closed = assigned_ticket(&db, &d, d.brightfield, None, d.bo).await;
    testing::set_state(&db, closed, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    assert_eq!(
        give(&admin, d.bo, json!({"kind": "list", "customer_ids": []})).await,
        (StatusCode::OK, json!({"unassigned": 1}))
    );
    assert_eq!(assignee(&d, bo_s).await, Value::Null);
    assert_eq!(assignee(&d, closed).await, json!(d.bo));
    assert_eq!(assignee(&d, pia_s).await, json!(d.pia));

    let both = json!({"kind": "list", "customer_ids": [d.oakmont, d.brightfield]});
    for widened in [both, json!({"kind": "all"})] {
        assert_eq!(
            give(&admin, d.pia, widened).await,
            (StatusCode::OK, json!({"unassigned": 0}))
        );
        assert_eq!(assignee(&d, pia_s).await, json!(d.pia));
    }
}
