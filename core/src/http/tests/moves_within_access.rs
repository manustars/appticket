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
/// Lena, limited to Brightfield, Ines, limited to Brightfield and Oakmont, and Omar, with access to
/// all customers, move tickets; Rita, limited to Brightfield, and Remo, with access to all
/// customers, may not.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    ada: Uuid,
    ada_ticket: i64,
    closed_ticket: i64,
    otto: Uuid,
    otto_ticket: i64,
    lena: Client,
    ines: Client,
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
    let both = CustomerAccess::Only(vec![brightfield, oakmont]);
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
        ines: agent_with(db, "ines@northgate.test", &mover, &both).await,
        rita: agent_with(db, "rita@northgate.test", &[], &brightfield_only).await,
        omar: agent_with(db, "omar@northgate.test", &mover, &CustomerAccess::All).await,
        remo: agent_with(db, "remo@northgate.test", &[], &CustomerAccess::All).await,
    }
}

/// The ways of moving to another customer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Route {
    /// A ticket moved alone, its requester removed from it.
    TicketAlone,
    /// A ticket moved with its requester, and all of their tickets.
    TicketWithRequester,
    /// A requester moved from their page, with all of their tickets.
    RequesterFromPage,
    /// What moving a requester from their page would do.
    Preview,
}

const ROUTES: [Route; 4] = [
    Route::TicketAlone,
    Route::TicketWithRequester,
    Route::RequesterFromPage,
    Route::Preview,
];

/// The routes that change something, without the preview.
const MOVES: [Route; 3] = [
    Route::TicketAlone,
    Route::TicketWithRequester,
    Route::RequesterFromPage,
];

/// The ticket `number`, of `requester`, and that requester, which a route moves.
#[derive(Clone, Copy)]
struct Moving {
    number: i64,
    requester: Uuid,
}

impl Route {
    /// Moves, or previews moving, `what` to `customer` as `api`; returns the answer.
    async fn take(self, api: &Client, what: Moving, customer: Uuid) -> (StatusCode, Value) {
        let Moving { number, requester } = what;
        let on_ticket = format!("/api/tickets/{number}/customer");
        match self {
            Route::TicketAlone => {
                let body = json!({"customer_id": customer, "requester": "remove"});
                api.call("PUT", &on_ticket, Some(body)).await
            }
            Route::TicketWithRequester => {
                let body = json!({"customer_id": customer, "requester": "move"});
                api.call("PUT", &on_ticket, Some(body)).await
            }
            Route::RequesterFromPage => {
                let body = json!({"customer_id": customer});
                let uri = format!("/api/requesters/{requester}/move");
                api.call("POST", &uri, Some(body)).await
            }
            Route::Preview => {
                let uri =
                    format!("/api/requesters/{requester}/move-preview?customer_id={customer}");
                api.call("GET", &uri, None).await
            }
        }
    }
}

/// What `api` answers on each of `routes` moving `what` to `customer`, by route.
async fn answers(
    api: &Client,
    routes: &[Route],
    what: Moving,
    customer: Uuid,
) -> Vec<(Route, (StatusCode, Value))> {
    let mut answers = Vec::new();
    for &route in routes {
        answers.push((route, route.take(api, what, customer).await));
    }
    answers
}

/// The statuses of [`answers`], by route.
async fn statuses(
    api: &Client,
    routes: &[Route],
    what: Moving,
    customer: Uuid,
) -> Vec<(Route, StatusCode)> {
    answers(api, routes, what, customer)
        .await
        .into_iter()
        .map(|(route, (status, _))| (route, status))
        .collect()
}

/// `answer` on each of `routes`, by route.
fn on_each<T>(routes: &[Route], answer: impl Fn(Route) -> T) -> Vec<(Route, T)> {
    routes.iter().map(|&route| (route, answer(route))).collect()
}

/// The answer for something that does not exist.
fn not_found(what: &str) -> (StatusCode, Value) {
    (
        StatusCode::NOT_FOUND,
        json!({ "error": format!("{what} not found.") }),
    )
}

/// What is not found when the ticket or the requester a route moves is not: the ticket on a
/// ticket, the requester on their page.
fn moved_not_found(route: Route) -> (StatusCode, Value) {
    match route {
        Route::TicketAlone | Route::TicketWithRequester => not_found("Ticket"),
        Route::RequesterFromPage | Route::Preview => not_found("Requester"),
    }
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
    let customer_not_found = on_each(&ROUTES, |_| not_found("Customer"));
    for limited in [&d.lena, &d.rita] {
        for number in [d.ada_ticket, d.closed_ticket] {
            let what = Moving {
                number,
                requester: d.ada,
            };
            for customer in [d.oakmont, nowhere] {
                assert_eq!(
                    answers(limited, &ROUTES, what, customer).await,
                    customer_not_found,
                    "ticket {number}"
                );
            }
        }
    }
    let ada_s = Moving {
        number: d.ada_ticket,
        requester: d.ada,
    };
    assert_eq!(
        answers(&d.omar, &ROUTES, ada_s, nowhere).await,
        customer_not_found
    );

    assert_eq!(
        statuses(&d.remo, &ROUTES, ada_s, d.oakmont).await,
        [
            (Route::TicketAlone, StatusCode::FORBIDDEN),
            (Route::TicketWithRequester, StatusCode::FORBIDDEN),
            (Route::RequesterFromPage, StatusCode::FORBIDDEN),
            (Route::Preview, StatusCode::OK),
        ],
        "the preview needs no permission"
    );
    let closed = Moving {
        number: d.closed_ticket,
        requester: d.ada,
    };
    assert_eq!(
        statuses(
            &d.omar,
            &[Route::TicketAlone, Route::TicketWithRequester],
            closed,
            d.oakmont
        )
        .await,
        [
            (Route::TicketAlone, StatusCode::CONFLICT),
            (Route::TicketWithRequester, StatusCode::CONFLICT),
        ],
        "a closed ticket does not move"
    );
    assert_eq!(seen(&d).await, before, "nothing moved");

    crate::customers::offboard(&db, d.oakmont).await.unwrap();
    let before = seen(&d).await;
    for limited in [&d.lena, &d.rita] {
        assert_eq!(
            answers(limited, &ROUTES, ada_s, d.oakmont).await,
            customer_not_found
        );
    }
    assert_eq!(
        statuses(&d.omar, &ROUTES, ada_s, d.oakmont).await,
        [
            (Route::TicketAlone, StatusCode::CONFLICT),
            (Route::TicketWithRequester, StatusCode::CONFLICT),
            (Route::RequesterFromPage, StatusCode::CONFLICT),
            (Route::Preview, StatusCode::OK),
        ],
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
    let expected = on_each(&ROUTES, moved_not_found);
    let otto_s = Moving {
        number: d.otto_ticket,
        requester: d.otto,
    };
    let nothing = Moving {
        number: 999_999,
        requester: Uuid::new_v4(),
    };
    for limited in [&d.lena, &d.rita] {
        assert_eq!(
            answers(limited, &ROUTES, otto_s, d.brightfield).await,
            expected
        );
        assert_eq!(
            answers(limited, &ROUTES, nothing, d.brightfield).await,
            expected
        );
    }
    assert_eq!(
        answers(&d.omar, &ROUTES, nothing, d.brightfield).await,
        expected
    );
    assert_eq!(seen(&d).await, before, "nothing moved");
}

/// A new requester of `from` at `email` with a ticket.
async fn requester_with_ticket(db: &PgPool, from: Uuid, email: &str) -> Moving {
    let requester = testing::requester(db, from, email).await;
    let number = testing::ticket(db, from, Some(requester), &format!("<{email}>")).await;
    Moving { number, requester }
}

/// The customer of the ticket `number`, as an agent with access to all customers reads it.
async fn customer_of(d: &Desk, number: i64) -> Value {
    d.omar.get(&format!("/api/tickets/{number}")).await["customer"]["id"].clone()
}

/// The customer of `requester`, as an agent with access to all customers reads it.
async fn requester_customer(d: &Desk, requester: Uuid) -> Value {
    d.omar.get(&format!("/api/requesters/{requester}")).await["customer"]["id"].clone()
}

/// Within the access, a ticket moves alone and with its requester, and a requester moves from
/// their page after its preview, for an agent limited to both customers as for one with access to
/// all customers.
#[sqlx::test]
async fn moves_within_the_access_are_made_as_before(db: PgPool) {
    let d = desk(&db).await;
    for (mover, name) in [(&d.ines, "ines"), (&d.omar, "omar")] {
        let made = async |route: Route, what: Moving| {
            let (status, json) = route.take(mover, what, d.oakmont).await;
            assert_eq!(status, StatusCode::OK, "{name} {route:?}: {json}");
            json
        };
        let new = |kind: &str| format!("{kind}.{name}@brightfield.test");
        let alone = requester_with_ticket(&db, d.brightfield, &new("alone")).await;
        let along = requester_with_ticket(&db, d.brightfield, &new("along")).await;
        let paged = requester_with_ticket(&db, d.brightfield, &new("paged")).await;
        let moved_one = json!({"moved": 1, "unlinked": 0});

        assert_eq!(made(Route::TicketAlone, alone).await, moved_one, "{name}");
        assert_eq!(
            made(Route::TicketWithRequester, along).await,
            moved_one,
            "{name}"
        );
        assert_eq!(made(Route::Preview, paged).await["tickets"], 1, "{name}");
        assert_eq!(
            made(Route::RequesterFromPage, paged).await,
            moved_one,
            "{name}"
        );

        for what in [alone, along, paged] {
            assert_eq!(
                customer_of(&d, what.number).await,
                json!(d.oakmont),
                "{name}"
            );
        }
        for (requester, customer) in [
            (alone.requester, d.brightfield),
            (along.requester, d.oakmont),
            (paged.requester, d.oakmont),
        ] {
            assert_eq!(
                requester_customer(&d, requester).await,
                json!(customer),
                "{name}"
            );
        }
    }
}

/// A ticket or a requester moved out of the agent's access, here to Fernhill, while their move to
/// Oakmont waits for it, is not found once the move reads it, before the refusal of a ticket or a
/// requester that has just changed, and stays where it was moved to. The move waits for the ticket
/// moved alone, and for the requester otherwise, which a transaction holds while it moves them.
#[sqlx::test]
async fn a_ticket_or_requester_moved_out_of_the_access_while_a_move_waits_is_not_found(db: PgPool) {
    testing::let_tickets_change_past_the_core(&db).await;
    let d = desk(&db).await;
    let fernhill = testing::customer(&db, "Fernhill").await;
    for route in MOVES {
        let what = requester_with_ticket(
            &db,
            d.brightfield,
            &format!("{route:?}@brightfield.test").to_lowercase(),
        )
        .await;
        let mut elsewhere = db.begin().await.unwrap();
        let moving_elsewhere = match route {
            Route::TicketAlone => sqlx::query(
                "UPDATE tickets SET customer_id = $2, requester_id = NULL WHERE number = $1",
            )
            .bind(what.number),
            // The foreign key cascades the requester's customer to their tickets.
            _ => sqlx::query("UPDATE requesters SET customer_id = $2 WHERE id = $1")
                .bind(what.requester),
        };
        moving_elsewhere
            .bind(fernhill)
            .execute(&mut *elsewhere)
            .await
            .unwrap();

        let (answer, ()) = tokio::join!(route.take(&d.ines, what, d.oakmont), async {
            assert!(
                testing::some_statement_waits_for_a_lock(&db).await,
                "{route:?} waits"
            );
            elsewhere.commit().await.unwrap();
        });
        assert_eq!(answer, moved_not_found(route), "{route:?}");
        assert_eq!(
            customer_of(&d, what.number).await,
            json!(fernhill),
            "{route:?}"
        );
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
