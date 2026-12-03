//! Moving tickets and requesters within the customer access (ADR 0012): a move, and the preview of
//! a requester's move, reach two customers, and a customer outside the access, the one moved from
//! or the one moved to, does not exist for the agent; the choice of the customer to move to offers
//! only the agent's customers.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Brightfield with Ada, her ticket and a closed ticket, and Oakmont with Otto and his ticket.
/// Lena, limited to Brightfield, and Omar, with access to all customers, move tickets; Rita,
/// limited to Brightfield, and Remo, with access to all customers, may not.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    ada: Uuid,
    ada_ticket: i64,
    closed_ticket: i64,
    otto: Uuid,
    otto_ticket: i64,
    lena: Client,
    rita: Client,
    omar: Client,
    remo: Client,
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    let closed_ticket = testing::ticket(db, brightfield, None, "<closed@brightfield.test>").await;
    testing::set_state(db, closed_ticket, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    let brightfield_only = CustomerAccess::Only(vec![brightfield]);
    let mover = [Permission::MoveTickets];
    Desk {
        brightfield,
        oakmont,
        ada,
        ada_ticket: testing::ticket(db, brightfield, Some(ada), "<ada@brightfield.test>").await,
        closed_ticket,
        otto,
        otto_ticket: testing::ticket(db, oakmont, Some(otto), "<otto@oakmont.test>").await,
        lena: agent_with(db, "lena@northgate.test", &mover, &brightfield_only).await,
        rita: agent_with(db, "rita@northgate.test", &[], &brightfield_only).await,
        omar: agent_with(db, "omar@northgate.test", &mover, &CustomerAccess::All).await,
        remo: agent_with(db, "remo@northgate.test", &[], &CustomerAccess::All).await,
    }
}

/// A request to the API: method, path and body.
type Request = (&'static str, String, Option<Value>);

/// Every way of moving to `customer`: the ticket `number` alone and with its requester, the
/// requester `requester` from their page, and the preview of that move.
fn moves(number: i64, requester: Uuid, customer: Uuid) -> Vec<Request> {
    let on_ticket = format!("/api/tickets/{number}/customer");
    vec![
        (
            "PUT",
            on_ticket.clone(),
            Some(json!({"customer_id": customer, "requester": "remove"})),
        ),
        (
            "PUT",
            on_ticket,
            Some(json!({"customer_id": customer, "requester": "move"})),
        ),
        (
            "POST",
            format!("/api/requesters/{requester}/move"),
            Some(json!({"customer_id": customer})),
        ),
        (
            "GET",
            format!("/api/requesters/{requester}/move-preview?customer_id={customer}"),
            None,
        ),
    ]
}

/// What `api` answers to each request of `requests`, in order.
async fn answers(api: &Client, requests: Vec<Request>) -> Vec<(StatusCode, Value)> {
    let mut answers = Vec::new();
    for (method, uri, body) in requests {
        answers.push(api.call(method, &uri, body).await);
    }
    answers
}

/// The answer for something that does not exist.
fn not_found(what: &str) -> (StatusCode, Value) {
    (
        StatusCode::NOT_FOUND,
        json!({ "error": format!("{what} not found.") }),
    )
}

/// What an agent with access to all customers sees of Ada, her ticket and Otto.
async fn seen(d: &Desk) -> [Value; 3] {
    [
        d.omar.get(&format!("/api/requesters/{}", d.ada)).await,
        d.omar.get(&format!("/api/tickets/{}", d.ada_ticket)).await,
        d.omar.get(&format!("/api/requesters/{}", d.otto)).await,
    ]
}

/// Moving Brightfield's ticket or requester to Oakmont, or previewing it, is not found for an agent
/// limited to Brightfield, with the very answer given for a customer that does not exist to them
/// and to an agent with access to all customers, and before the role's refusal, a closed ticket's
/// refusal and an offboarded customer's refusal, which agents with access to all customers still
/// get. Nothing moves.
#[sqlx::test]
async fn moving_to_a_customer_outside_the_access_is_not_found_as_to_one_that_does_not_exist(
    db: PgPool,
) {
    let d = desk(&db).await;
    let before = seen(&d).await;
    let nowhere = Uuid::new_v4();
    let customer_not_found = vec![not_found("Customer"); 4];
    for limited in [&d.lena, &d.rita] {
        for number in [d.ada_ticket, d.closed_ticket] {
            assert_eq!(
                answers(limited, moves(number, d.ada, d.oakmont)).await,
                customer_not_found,
                "ticket {number}"
            );
            assert_eq!(
                answers(limited, moves(number, d.ada, nowhere)).await,
                customer_not_found,
                "ticket {number}"
            );
        }
    }
    assert_eq!(
        answers(&d.omar, moves(d.ada_ticket, d.ada, nowhere)).await,
        customer_not_found
    );

    let statuses = async |api: &Client, requests: Vec<Request>| {
        answers(api, requests)
            .await
            .into_iter()
            .map(|(status, _)| status)
            .collect::<Vec<_>>()
    };
    let refused = StatusCode::FORBIDDEN;
    assert_eq!(
        statuses(&d.remo, moves(d.ada_ticket, d.ada, d.oakmont)).await,
        [refused, refused, refused, StatusCode::OK],
        "the preview needs no permission"
    );
    let mut closed_ticket_moves = moves(d.closed_ticket, d.ada, d.oakmont);
    closed_ticket_moves.truncate(2);
    let closed = StatusCode::CONFLICT;
    assert_eq!(
        statuses(&d.omar, closed_ticket_moves).await,
        [closed, closed],
        "a closed ticket does not move"
    );
    assert_eq!(seen(&d).await, before, "nothing moved");

    crate::customers::offboard(&db, d.oakmont).await.unwrap();
    let before = seen(&d).await;
    for limited in [&d.lena, &d.rita] {
        assert_eq!(
            answers(limited, moves(d.ada_ticket, d.ada, d.oakmont)).await,
            customer_not_found
        );
    }
    let offboarded = StatusCode::CONFLICT;
    assert_eq!(
        statuses(&d.omar, moves(d.ada_ticket, d.ada, d.oakmont)).await,
        [offboarded, offboarded, offboarded, StatusCode::OK],
        "an offboarded customer gets no tickets"
    );
    assert_eq!(seen(&d).await, before, "nothing moved");
}

/// Moving Oakmont's ticket or requester to Brightfield, or previewing it, is not found for an agent
/// limited to Brightfield, with the very answer given for a ticket or a requester that does not
/// exist to them and to an agent with access to all customers. Nothing moves.
#[sqlx::test]
async fn moving_from_a_customer_outside_the_access_is_not_found_as_from_one_that_does_not_exist(
    db: PgPool,
) {
    let d = desk(&db).await;
    let before = seen(&d).await;
    let expected = vec![
        not_found("Ticket"),
        not_found("Ticket"),
        not_found("Requester"),
        not_found("Requester"),
    ];
    let nobody = Uuid::new_v4();
    for limited in [&d.lena, &d.rita] {
        assert_eq!(
            answers(limited, moves(d.otto_ticket, d.otto, d.brightfield)).await,
            expected
        );
        assert_eq!(
            answers(limited, moves(999_999, nobody, d.brightfield)).await,
            expected
        );
    }
    assert_eq!(
        answers(&d.omar, moves(999_999, nobody, d.brightfield)).await,
        expected
    );
    assert_eq!(seen(&d).await, before, "nothing moved");
}

/// A new requester of `from` at `email` with a ticket; returns both.
async fn requester_with_ticket(db: &PgPool, from: Uuid, email: &str) -> (Uuid, i64) {
    let requester = testing::requester(db, from, email).await;
    let number = testing::ticket(db, from, Some(requester), &format!("<{email}>")).await;
    (requester, number)
}

/// Within the access, a ticket moves alone and with its requester, and a requester moves from
/// their page after its preview, for an agent limited to both customers as for one with access to
/// all customers.
#[sqlx::test]
async fn moves_within_the_access_are_made_as_before(db: PgPool) {
    let d = desk(&db).await;
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::MoveTickets],
        &CustomerAccess::Only(vec![d.brightfield, d.oakmont]),
    )
    .await;
    let customer_of = async |number: i64| {
        d.omar.get(&format!("/api/tickets/{number}")).await["customer"]["id"].clone()
    };
    for (mover, name) in [(&ines, "ines"), (&d.omar, "omar")] {
        let (alone, alone_ticket) = requester_with_ticket(
            &db,
            d.brightfield,
            &format!("alone.{name}@brightfield.test"),
        )
        .await;
        let (along, along_ticket) = requester_with_ticket(
            &db,
            d.brightfield,
            &format!("along.{name}@brightfield.test"),
        )
        .await;
        let (paged, paged_ticket) = requester_with_ticket(
            &db,
            d.brightfield,
            &format!("paged.{name}@brightfield.test"),
        )
        .await;
        let made = async |(method, uri, body): Request| {
            let (status, json) = mover.call(method, &uri, body).await;
            assert_eq!(status, StatusCode::OK, "{name}: {method} {uri}: {json}");
            json
        };
        let moved_one = json!({"moved": 1, "unlinked": 0});
        let mut alone_moves = moves(alone_ticket, alone, d.oakmont);
        assert_eq!(made(alone_moves.remove(0)).await, moved_one, "{name}");
        let mut along_moves = moves(along_ticket, along, d.oakmont);
        assert_eq!(made(along_moves.remove(1)).await, moved_one, "{name}");
        let mut paged_moves = moves(paged_ticket, paged, d.oakmont);
        assert_eq!(made(paged_moves.remove(3)).await["tickets"], 1, "{name}");
        assert_eq!(made(paged_moves.remove(2)).await, moved_one, "{name}");

        for number in [alone_ticket, along_ticket, paged_ticket] {
            assert_eq!(customer_of(number).await, json!(d.oakmont), "{name}");
        }
        for (requester, customer) in [(alone, d.brightfield), (along, d.oakmont)] {
            let page = d.omar.get(&format!("/api/requesters/{requester}")).await;
            assert_eq!(page["customer"]["id"], json!(customer), "{name}");
        }
    }
}

/// The choice of the customer to move to, on a ticket and on a requester's page, reads the list of
/// customers, which offers a limited agent only their customers and an agent with access to all
/// customers every customer.
#[sqlx::test]
async fn the_choice_of_destination_offers_only_the_agent_s_customers(db: PgPool) {
    let d = desk(&db).await;
    let names = async |api: &Client| {
        api.get("/api/customers")
            .await
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&d.lena).await, ["Brightfield"]);
    assert_eq!(names(&d.omar).await, ["Brightfield", "Oakmont"]);
}
