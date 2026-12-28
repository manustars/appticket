//! A ticket is resolved with its solution written, and closed only once resolved (docs/domain-rules.md,
//! "Tickets"): a reply on a ticket with a requester, an internal note on one with nobody to reply to,
//! and one message for all the children of a parent. Asked for otherwise, on any route, the change is
//! refused with a code and nothing changes.
//!
//! The test clock starts on Monday 2 March 2026 at 10:00 in Rome, 09:00 in UTC.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::ticket_deadlines::Desk;
use super::{ADA, Client, addon, agent_with, crossed, ticket_id};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::roles::Permission;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const CREATED: StatusCode = StatusCode::CREATED;
const SENT: StatusCode = StatusCode::ACCEPTED;
const REFUSED: StatusCode = StatusCode::CONFLICT;
const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
const NOT_FOUND: StatusCode = StatusCode::NOT_FOUND;

const MISSING_REPLY: &str = "A ticket is resolved with its solution: write it in a reply to the \
                             requester that sets the ticket to resolved.";
const MISSING_NOTE: &str = "A ticket is resolved with its solution: this one has no requester to \
                            reply to, so write it in an internal note that resolves the ticket.";
const NOT_RESOLVED: &str = "Only a resolved ticket is closed: resolve it first, with its solution.";

/// A desk with Ada, a requester of Brightfield.
async fn desk(db: PgPool) -> Desk {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    desk
}

/// Ada departs, and her address passes to a new requester of another customer: the tickets she had
/// keep a requester nobody can reply to.
async fn ada_leaves(desk: &Desk) {
    let ada: Uuid =
        sqlx::query_scalar("SELECT requester_id FROM requester_addresses WHERE address = $1")
            .bind(ADA)
            .fetch_one(&desk.db)
            .await
            .unwrap();
    let depart = format!("/api/requesters/{ada}/depart");
    let (status, answer) = desk.admin.call("POST", &depart, None).await;
    assert!(status.is_success(), "{answer}");
    let harbor = testing::customer(&desk.db, "Harbor Lane").await;
    opened(desk, harbor, Some(ADA)).await;
}

fn uri(number: i64, what: &str) -> String {
    format!("/api/tickets/{number}/{what}")
}

/// `agent` asks for the state `state` of the ticket, with nothing written.
async fn asks(agent: &Client, number: i64, state: &str) -> (StatusCode, Value) {
    let body = super::state_change(state);
    agent.call("PUT", &uri(number, "state"), Some(body)).await
}

async fn replies(agent: &Client, number: i64, body: &str, then: &str) -> (StatusCode, Value) {
    let reply = json!({"body": body, "then": then});
    agent
        .call("POST", &uri(number, "replies"), Some(reply))
        .await
}

/// `agent` resolves the ticket with the note `body`.
async fn notes(agent: &Client, number: i64, body: &str) -> (StatusCode, Value) {
    let note = json!({"body": body, "resolve": true});
    agent.call("POST", &uri(number, "notes"), Some(note)).await
}

fn refused(error: &str, code: &str) -> (StatusCode, Value) {
    (REFUSED, json!({"error": error, "code": code}))
}

/// What the ticket says, and its history.
async fn whole(api: &Client, number: i64) -> (Value, Value) {
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    (ticket, api.get(&uri(number, "history")).await)
}

/// What was written on the ticket, in order: whether a note, a reply or a message received, and the
/// text.
async fn written(api: &Client, number: i64) -> Vec<(String, String)> {
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    let entries = ticket["timeline"].as_array().unwrap().iter();
    entries
        .map(|entry| {
            let text = |field: &str| entry[field].as_str().unwrap().to_owned();
            match (entry["kind"].as_str(), entry["direction"].as_str()) {
                (Some("note"), _) => ("note".into(), text("body")),
                (_, direction) => (direction.unwrap().to_owned(), text("body_text")),
            }
        })
        .collect()
}

fn entry(kind: &str, text: &str) -> (String, String) {
    (kind.to_owned(), text.to_owned())
}

async fn state(api: &Client, number: i64) -> Value {
    whole(api, number).await.0["state"].clone()
}

/// A ticket of the customer opened by hand, for the requester with the address if one is given.
async fn opened(desk: &Desk, customer: Uuid, requester: Option<&str>) -> i64 {
    let body = json!({"customer_id": customer, "title": "VPN down", "requester_email": requester});
    super::ticket_origin::opened(&desk.admin, "/api/tickets", body).await
}

#[sqlx::test]
async fn a_ticket_with_a_requester_is_resolved_only_with_a_reply(db: PgPool) {
    let desk = desk(db).await;
    let admin = &desk.admin;
    let number = desk.ada_writes().await;
    let draft = json!({"mode": "reply", "body": "Restart it."});
    admin
        .does("PUT", &uri(number, "draft"), draft.clone(), DONE)
        .await;
    for waits in [false, true] {
        if waits {
            admin.moves(number, "waiting").await;
        }
        let before = whole(admin, number).await;
        let missing = refused(MISSING_REPLY, "solution_missing");
        assert_eq!(asks(admin, number, "resolved").await, missing);
        assert_eq!(notes(admin, number, "Restarted it.").await, missing);
        // Spaces only, those of other scripts and the one that does not break included.
        for nothing in ["", " \n\t", "\u{a0}\u{3000}\u{2003}"] {
            assert_eq!(replies(admin, number, nothing, "resolved").await, missing);
            assert_eq!(notes(admin, number, nothing).await, missing);
        }
        assert_eq!(whole(admin, number).await, before, "nothing changed");
        let kept = admin.get(&uri(number, "draft")).await;
        assert_eq!(kept["body"], draft["body"], "the draft stays");
    }

    let (status, answer) = replies(admin, number, "Restart it.", "resolved").await;
    assert_eq!(status, SENT, "{answer}");
    assert_eq!(state(admin, number).await, "resolved");
    assert_eq!(
        written(admin, number).await.last(),
        Some(&entry("outbound", "Restart it."))
    );
    assert_eq!(
        asks(admin, number, "resolved").await.0,
        DONE,
        "asked again of a resolved ticket, nothing changes"
    );
}

#[sqlx::test]
async fn a_ticket_without_a_requester_is_resolved_with_a_note(db: PgPool) {
    let desk = desk(db).await;
    let admin = &desk.admin;
    let number = opened(&desk, desk.brightfield, None).await;
    let before = whole(admin, number).await;
    let missing = refused(MISSING_NOTE, "solution_missing");
    assert_eq!(asks(admin, number, "resolved").await, missing);
    for nothing in ["", " \n", "\u{a0}\u{3000}"] {
        assert_eq!(notes(admin, number, nothing).await, missing);
    }
    assert_eq!(whole(admin, number).await, before, "nothing changed");

    // A note that does not say it is the solution leaves the ticket as it is.
    let note = json!({"body": "Looking into it."});
    admin
        .does("POST", &uri(number, "notes"), note, CREATED)
        .await;
    assert_eq!(state(admin, number).await, "open");
    let (status, answer) = notes(admin, number, " Switched the router. ").await;
    assert_eq!(status, CREATED, "{answer}");
    let (ticket, history) = whole(admin, number).await;
    assert_eq!(ticket["state"], "resolved");
    assert_eq!(
        written(admin, number).await,
        [
            entry("note", "Looking into it."),
            entry("note", "Switched the router."),
        ]
    );
    assert_eq!(
        history[0]["at"], ticket["timeline"][1]["created_at"],
        "the solution and the change of state are one"
    );
    // One more on a resolved ticket is a note as any other.
    assert_eq!(notes(admin, number, "All day.").await.0, CREATED);
    assert_eq!(asks(admin, number, "closed").await.0, DONE);
    assert_eq!(
        notes(admin, number, "Again.").await.0,
        REFUSED,
        "a closed ticket is not resolved again"
    );
}

/// The replies on a ticket without a requester go to the key requesters: one that resolves it is its
/// solution, kept as a note as any other there.
#[sqlx::test]
async fn a_reply_to_the_key_requesters_that_resolves_is_kept_as_a_note_too(db: PgPool) {
    let desk = desk(db).await;
    let ivo = testing::requester(&desk.db, desk.brightfield, "ivo@brightfield.test").await;
    crate::key_requesters::mark(&desk.db, ivo, None)
        .await
        .unwrap();
    let number = opened(&desk, desk.brightfield, None).await;
    let missing = refused(MISSING_NOTE, "solution_missing");
    assert_eq!(replies(&desk.admin, number, " ", "resolved").await, missing);
    assert_eq!(
        replies(&desk.admin, number, "It is back.", "resolved")
            .await
            .0,
        SENT
    );
    let mut on_it = written(&desk.admin, number).await;
    on_it.sort();
    assert_eq!(
        on_it,
        [
            entry("note", "It is back."),
            entry("outbound", "It is back.")
        ]
    );
    // Written once more on the resolved ticket, it is a reply and no solution.
    assert_eq!(
        replies(&desk.admin, number, "Still up.", "resolved")
            .await
            .0,
        SENT
    );
    assert_eq!(written(&desk.admin, number).await.len(), 3);
}

/// A requester who departed can be left with no address: nobody can be replied to, and the ticket is
/// not stuck.
#[sqlx::test]
async fn a_ticket_whose_requester_has_no_address_left_is_resolved_with_a_note(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.ada_writes().await;
    ada_leaves(&desk).await;

    let missing = refused(MISSING_NOTE, "solution_missing");
    assert_eq!(asks(&desk.admin, number, "resolved").await, missing);
    assert_eq!(notes(&desk.admin, number, "Done.").await.0, CREATED);
    assert_eq!(state(&desk.admin, number).await, "resolved");
}

#[sqlx::test]
async fn only_a_resolved_ticket_is_closed(db: PgPool) {
    let desk = desk(db).await;
    let admin = &desk.admin;
    let number = desk.ada_writes().await;
    let not_resolved = refused(NOT_RESOLVED, "ticket_not_resolved");
    for from in ["open", "waiting"] {
        admin.moves(number, from).await;
        let before = whole(admin, number).await;
        assert_eq!(asks(admin, number, "closed").await, not_resolved);
        assert_eq!(
            replies(admin, number, "Bye.", "closed").await,
            not_resolved,
            "nor with a reply, which is not sent"
        );
        assert_eq!(whole(admin, number).await, before, "nothing changed");
    }
    admin.moves(number, "resolved").await;
    admin.moves(number, "open").await;
    assert_eq!(
        asks(admin, number, "closed").await,
        not_resolved,
        "reopened, it is resolved again first"
    );
    assert_eq!(
        asks(admin, number, "resolved").await,
        refused(MISSING_REPLY, "solution_missing"),
        "undoing the reopening gives no solution"
    );
    admin.moves(number, "resolved").await;
    assert_eq!(asks(admin, number, "closed").await.0, DONE);
    assert_eq!(state(admin, number).await, "closed");
}

/// A ticket resolved with nothing written, before a solution was asked for, is closed, or reopened and
/// then resolved with its solution, as any other.
#[sqlx::test]
async fn a_ticket_resolved_before_a_solution_was_asked_for_goes_on(db: PgPool) {
    let desk = desk(db).await;
    let [closed, reopened] = [desk.ada_writes().await, desk.ada_writes().await];
    for number in [closed, reopened] {
        desk.admin.moves_as_before(number, "resolved").await;
    }
    assert_eq!(asks(&desk.admin, closed, "closed").await.0, DONE);
    assert_eq!(asks(&desk.admin, reopened, "open").await.0, DONE);
    assert_eq!(
        asks(&desk.admin, reopened, "resolved").await,
        refused(MISSING_REPLY, "solution_missing")
    );
}

/// An empty text is nothing written, whatever it was sent as: the refusal says how the ticket's own
/// solution is written, or, on a ticket resolved already, that the text is missing.
#[sqlx::test]
async fn an_empty_text_is_refused_for_what_the_ticket_needs(db: PgPool) {
    let desk = desk(db).await;
    let admin = &desk.admin;
    let unreachable = desk.ada_writes().await;
    let resolved = desk.ada_writes().await;
    admin.moves(resolved, "resolved").await;
    let empty = |why: &str| (REFUSED, json!({"error": why}));
    assert_eq!(
        notes(admin, resolved, "").await,
        empty("A note cannot be empty.")
    );
    assert_eq!(
        replies(admin, resolved, " ", "resolved").await,
        empty("A reply cannot be empty.")
    );
    ada_leaves(&desk).await;
    let missing = refused(MISSING_NOTE, "solution_missing");
    assert_eq!(asks(admin, unreachable, "resolved").await, missing);
    assert_eq!(replies(admin, unreachable, " ", "resolved").await, missing);
    assert_eq!(notes(admin, unreachable, " ").await, missing);
}

#[sqlx::test]
async fn an_agent_closes_a_ticket_an_addon_resolved_without_a_text(db: PgPool) {
    let desk = desk(db).await;
    let scopes = [TICKETS_READ, TICKETS_WRITE];
    let bot = addon(&desk.db, &desk.admin, "watchtower", &scopes).await;
    let ticket = json!({"customer_id": desk.brightfield, "title": "Disk full"});
    let number = super::ticket_origin::opened(&bot, "/api/addon/tickets", ticket).await;
    let resolve = format!("/api/addon/tickets/{number}/resolve");
    assert_eq!(bot.call("POST", &resolve, None).await.0, DONE);
    assert_eq!(written(&desk.admin, number).await, []);
    assert_eq!(asks(&desk.admin, number, "closed").await.0, DONE);
}

/// First that the ticket is not found, then what the role does not allow, and only then that the
/// solution is missing.
#[sqlx::test]
async fn the_refusal_says_first_what_the_agent_may_not_do(db: PgPool) {
    let desk = desk(db).await;
    let db = &desk.db;
    let with_requester = desk.ada_writes().await;
    let without = opened(&desk, desk.brightfield, None).await;
    let harbor = testing::customer(db, "Harbor Lane").await;
    let agent = async |name: &str, permissions: &[Permission], access: CustomerAccess| {
        agent_with(db, &format!("{name}@northgate.test"), permissions, &access)
            .await
            .in_state(desk.state.clone())
    };
    let all = CustomerAccess::All;
    let works = agent("works", &[Permission::WorkTickets], all.clone()).await;
    let writes = agent("writes", &[Permission::Reply], all.clone()).await;
    let reads = agent("reads", &[], all).await;
    let elsewhere = agent(
        "elsewhere",
        &[Permission::WorkTickets, Permission::Reply],
        CustomerAccess::Only(vec![harbor]),
    )
    .await;
    let not_allowed = |permission: Permission| {
        let error = format!("Your role does not allow {}.", permission.doing());
        (FORBIDDEN, json!({ "error": error }))
    };
    let not_found = (NOT_FOUND, json!({"error": "Ticket not found."}));

    for number in [with_requester, without] {
        assert_eq!(asks(&elsewhere, number, "resolved").await, not_found);
        assert_eq!(replies(&elsewhere, number, "", "resolved").await, not_found);
        assert_eq!(notes(&elsewhere, number, "").await, not_found);
        assert_eq!(asks(&elsewhere, number, "closed").await, not_found);
        for agent in [&writes, &reads] {
            let refused = not_allowed(Permission::WorkTickets);
            assert_eq!(asks(agent, number, "resolved").await, refused);
            assert_eq!(asks(agent, number, "closed").await, refused);
            assert_eq!(notes(agent, number, "Done.").await, refused);
        }
    }
    let may_not_reply = not_allowed(Permission::Reply);
    assert_eq!(
        asks(&works, with_requester, "resolved").await,
        may_not_reply
    );
    assert_eq!(notes(&works, with_requester, "Done.").await, may_not_reply);
    assert_eq!(
        replies(&works, with_requester, "Done.", "resolved").await,
        may_not_reply
    );
    assert_eq!(
        replies(&writes, with_requester, "", "resolved").await,
        not_allowed(Permission::WorkTickets)
    );
    assert_eq!(
        replies(&writes, with_requester, "Bye.", "closed").await,
        not_allowed(Permission::WorkTickets)
    );
    assert_eq!(state(&desk.admin, with_requester).await, "open");
    assert_eq!(notes(&works, without, "Done.").await.0, CREATED);

    // Who only replies leaves a resolved ticket resolved, as it changes nothing of it.
    desk.admin.moves(with_requester, "resolved").await;
    assert_eq!(
        replies(&writes, with_requester, "Tell us if not.", "resolved")
            .await
            .0,
        SENT
    );
    assert_eq!(
        replies(&writes, with_requester, "Bye.", "closed").await,
        not_allowed(Permission::WorkTickets)
    );
}

/// A note on a parent is for agents with access to all customers: another cannot resolve one without a
/// requester, and reads that.
#[sqlx::test]
async fn a_limited_agent_does_not_resolve_a_parent_without_a_requester(db: PgPool) {
    let desk = desk(db).await;
    let own = testing::help_desk(&desk.db).await;
    let parent = opened(&desk, own, None).await;
    let child = opened(&desk, desk.brightfield, None).await;
    testing::attach(&desk.db, child, parent).await.unwrap();
    let access = CustomerAccess::Only(vec![own]);
    let lena = agent_with(&desk.db, "lena@northgate.test", &Permission::ALL, &access).await;
    let refused = (
        FORBIDDEN,
        json!({"error": "Only an agent with access to all customers can write internal notes on a \
                         parent ticket."}),
    );
    assert_eq!(asks(&lena, parent, "resolved").await, refused);
    assert_eq!(notes(&lena, parent, "Done.").await, refused);
    // Nor with a reply to its key requesters, whose text is kept as a note.
    let ivo = testing::requester(&desk.db, own, "ivo@northgate.test").await;
    crate::key_requesters::mark(&desk.db, ivo, None)
        .await
        .unwrap();
    assert_eq!(replies(&lena, parent, "Done.", "resolved").await, refused);
    assert_eq!(state(&desk.admin, parent).await, "open");
    assert_eq!(notes(&desk.admin, parent, "Done.").await.0, CREATED);
}

/// The requester goes, or writes, while the solution is on its way: whichever is first, no ticket is
/// left resolved without a solution or closed from open.
#[sqlx::test]
async fn two_changes_at_once_leave_no_ticket_without_its_solution(db: PgPool) {
    let desk = desk(db).await;
    let harbor = testing::customer(&desk.db, "Harbor Lane").await;
    let hold = "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE";
    for first in [true, false] {
        let number = desk.ada_writes().await;
        let id = ticket_id(&desk.db, number).await;
        let move_away = json!({"customer_id": harbor, "requester": "remove"});
        let customer = uri(number, "customer");
        let (solved, moved) = crossed(
            &desk.db,
            (hold, id),
            first,
            replies(&desk.admin, number, "Restart it.", "resolved"),
            desk.admin.call("PUT", &customer, Some(move_away)),
        )
        .await;
        assert_eq!(moved.0, StatusCode::OK, "{}", moved.1);
        assert_eq!(solved.0, if first { SENT } else { REFUSED }, "{}", solved.1);
        let now = state(&desk.admin, number).await;
        assert_eq!(now, if first { "resolved" } else { "open" });
        let outbound = written(&desk.admin, number).await;
        let sent = outbound.contains(&entry("outbound", "Restart it."));
        assert_eq!(sent, first, "{outbound:?}");
    }
    for first in [true, false] {
        let number = desk.ada_writes().await;
        desk.admin.moves(number, "resolved").await;
        let id = ticket_id(&desk.db, number).await;
        let (closed, reopened) = crossed(
            &desk.db,
            (hold, id),
            first,
            asks(&desk.admin, number, "closed"),
            asks(&desk.admin, number, "open"),
        )
        .await;
        assert_eq!(closed.0, if first { DONE } else { REFUSED });
        assert_eq!(reopened.0, if first { REFUSED } else { DONE });
    }
}

/// A child whose requester reads the message on another child of theirs has it as a reply too, sent
/// once; one without a requester has it as a note, also where a key requester is written to.
#[sqlx::test]
async fn resolving_the_children_gives_each_its_solution(db: PgPool) {
    let desk = desk(db).await;
    let db = &desk.db;
    let own = testing::help_desk(db).await;
    let harbor = testing::customer(db, "Harbor Lane").await;
    let ivo = testing::requester(db, harbor, "ivo@harbor.test").await;
    crate::key_requesters::mark(db, ivo, None).await.unwrap();
    let parent = opened(&desk, own, None).await;
    let first = desk.ada_writes().await;
    let second = desk.ada_writes().await;
    let nobodys = opened(&desk, desk.brightfield, None).await;
    let key = opened(&desk, harbor, None).await;
    for child in [first, second, nobodys, key] {
        testing::attach(db, child, parent).await.unwrap();
    }
    let body = json!({"body": "Mail works again."});
    let done = desk
        .admin
        .does(
            "POST",
            &uri(parent, "resolve-children"),
            body,
            StatusCode::OK,
        )
        .await;
    assert_eq!(done, json!({"resolved": 4, "people_written_to": 2}));
    let solution = "Mail works again.";
    for child in [first, second, nobodys, key] {
        assert_eq!(state(&desk.admin, child).await, "resolved");
    }
    for child in [first, second] {
        assert_eq!(
            written(&desk.admin, child).await.last(),
            Some(&entry("outbound", solution))
        );
    }
    assert_eq!(
        written(&desk.admin, nobodys).await,
        [entry("note", solution)]
    );
    let mut on_key = written(&desk.admin, key).await;
    on_key.sort();
    assert_eq!(
        on_key,
        [entry("note", solution), entry("outbound", solution)]
    );

    // Ada is sent it once: the outbox has nothing for the second child, whose copy reads as the one
    // sent does.
    let last = async |number: i64| -> Value {
        let ticket = desk.admin.get(&format!("/api/tickets/{number}")).await;
        ticket["timeline"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone()
    };
    assert_eq!(last(first).await["sent_on_ticket"], Value::Null);
    let sent_on = json!({"number": first, "title": "Printer jams"});
    assert_eq!(last(second).await["sent_on_ticket"], sent_on);
    let subject = format!("Re: Printer jams [#{second}]");
    assert_eq!(last(second).await["subject"], subject, "its own");
    assert_eq!(last(second).await["to_address"], ADA);
    let mail = desk.admin.get("/api/admin/mail").await;
    assert_eq!(mail["outbox"]["waiting"], 2, "Ada's and Ivo's: {mail}");
    let ada = Client::requester(db, ADA).await;
    let read = async |number: i64| {
        let ticket = ada.get(&format!("/api/portal/tickets/{number}")).await;
        ticket["conversation"].as_array().unwrap().len()
    };
    assert_eq!((read(first).await, read(second).await), (1, 1), "not sent");
    let mut sent: Vec<String> = super::portal_open_ticket::deliver(db, &desk.admin)
        .await
        .into_iter()
        .map(|(to, _)| to)
        .collect();
    sent.sort();
    assert_eq!(sent, [ADA, "ivo@harbor.test"], "each person once");
    assert_eq!((read(first).await, read(second).await), (2, 2), "sent");
    assert!(last(second).await["sent_at"].is_string());

    assert_eq!(asks(&desk.admin, second, "closed").await.0, DONE);

    // The other ticket is read as those that follow one another are: by its number only, when its
    // customer is outside the agent's access.
    let away = json!({"customer_id": harbor, "requester": "remove"});
    let moved = uri(first, "customer");
    desk.admin.does("PUT", &moved, away, StatusCode::OK).await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    let lena = agent_with(db, "lena@northgate.test", &Permission::ALL, &access).await;
    let seen = lena.get(&format!("/api/tickets/{second}")).await;
    let told = seen["timeline"].as_array().unwrap().last().unwrap();
    assert_eq!(
        told["sent_on_ticket"],
        json!({"number": first, "title": null})
    );
}

/// An address removed while the children are resolved, once the message to it is queued on one child
/// and before the other child keeps it, is a change to reload for: nothing is written.
#[sqlx::test]
async fn an_address_removed_while_the_children_are_resolved_is_told(db: PgPool) {
    let desk = desk(db).await;
    let db = &desk.db;
    make(&desk.admin, "Standard", office_hours()).await;
    let own = testing::help_desk(db).await;
    let parent = opened(&desk, own, None).await;
    let children = [desk.ada_writes().await, desk.ada_writes().await];
    for child in children {
        testing::attach(db, child, parent).await.unwrap();
    }
    let ada: Uuid =
        serde_json::from_value(whole(&desk.admin, children[0]).await.0["requester"]["id"].clone())
            .unwrap();
    crate::requesters::add_address(db, ada, "ada@home.test", &CustomerAccess::All)
        .await
        .unwrap();
    // The second child is settled after the message on the first is queued.
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM ticket_deadlines WHERE ticket_id = $1 FOR UPDATE")
        .bind(ticket_id(db, children[1]).await)
        .execute(&mut *holder)
        .await
        .unwrap();
    let resolving = async {
        let resolve = uri(parent, "resolve-children");
        let body = json!({"body": "Mail works again."});
        desk.admin.call("POST", &resolve, Some(body)).await
    };
    let removing = async {
        assert!(testing::some_statement_waits_for_a_lock(db).await);
        crate::requesters::remove_address(db, ada, ADA, None)
            .await
            .unwrap();
        holder.commit().await.unwrap();
    };
    let ((status, answer), ()) = tokio::join!(resolving, removing);
    assert_eq!(status, REFUSED, "{answer}");
    let error = answer["error"].as_str().unwrap();
    assert!(error.ends_with("reload and try again."), "{error}");
    for child in children {
        assert_eq!(state(&desk.admin, child).await, "open");
    }
}

/// With nobody left to reply to, a solution written as a note ends a first response still owed as
/// closing the ticket does: missed once past, else neither met nor missed.
#[sqlx::test]
async fn a_solution_in_a_note_ends_a_first_response_nobody_can_give(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let [in_time, late] = [desk.ada_writes().await, desk.ada_writes().await];
    ada_leaves(&desk).await;
    desk.at("2026-03-02T13:00:00Z");
    assert_eq!(
        notes(&desk.admin, in_time, "Restarted it.").await.0,
        CREATED
    );
    desk.at("2026-03-02T13:00:01Z");
    assert_eq!(notes(&desk.admin, late, "Restarted it.").await.0, CREATED);
    desk.at("2026-06-01T09:00:00Z");
    let solved = "solution by 2026-03-05T09:00:00Z met";
    assert_eq!(desk.stands(in_time).await, format!("Standard 1: {solved}"));
    assert_eq!(
        desk.stands(late).await,
        format!("Standard 1: first_response by 2026-03-02T13:00:00Z missed, {solved}")
    );
}

/// Once the solution was written in a note nobody awaits a first response, on a child too: another
/// priority, or a move, does not start it again, until the ticket is reopened.
#[sqlx::test]
async fn a_solution_in_a_note_is_not_followed_by_another_first_response(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let own = testing::help_desk(&desk.db).await;
    let parent = opened(&desk, own, None).await;
    let [alone, child, by_an_addon] = [
        desk.ada_writes().await,
        desk.ada_writes().await,
        desk.ada_writes().await,
    ];
    testing::attach(&desk.db, child, parent).await.unwrap();
    ada_leaves(&desk).await;
    desk.at("2026-03-02T10:00:00Z");
    assert_eq!(notes(&desk.admin, alone, "Restarted it.").await.0, CREATED);
    let resolve = uri(parent, "resolve-children");
    let body = json!({"body": "Mail works again."});
    desk.admin
        .does("POST", &resolve, body, StatusCode::OK)
        .await;
    // Resolved with nothing written, as an add-on does and as before the upgrade: still owed.
    desk.admin.moves_as_before(by_an_addon, "resolved").await;
    desk.at("2026-03-02T10:30:00Z");
    for number in [alone, child, by_an_addon] {
        desk.gives(number, "high").await;
    }
    let solved = "Standard 1: solution by 2026-03-05T09:00:00Z met";
    assert_eq!(desk.stands(alone).await, solved, "another priority");
    assert_eq!(desk.stands(child).await, solved, "a child");
    let owed = desk.stands(by_an_addon).await;
    assert!(
        owed.contains("first_response by 2026-03-02T11:30:00Z"),
        "{owed}"
    );
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    desk.moves_to(alone, oakmont, "remove").await;
    assert_eq!(desk.stands(alone).await, solved, "a move");
    desk.at("2026-03-02T10:40:00Z");
    desk.admin.moves(alone, "open").await;
    desk.gives(alone, "urgent").await;
    let again = desk.stands(alone).await;
    assert!(again.contains("first_response"), "reopened: {again}");
}

/// A solution sent as a reply is the first response of a ticket that had none, met or missed by its
/// instant, also on a child whose requester got it on another; every figure counts it so.
#[sqlx::test]
async fn the_first_response_ends_with_the_solution(db: PgPool) {
    let desk = desk(db).await;
    let sla = make(&desk.admin, "Standard", office_hours()).await;
    let own = testing::help_desk(&desk.db).await;
    let parent = opened(&desk, own, None).await;
    let [phone, first, second, late] = [
        desk.ada_writes().await,
        desk.ada_writes().await,
        desk.ada_writes().await,
        desk.ada_writes().await,
    ];
    for child in [first, second] {
        testing::attach(&desk.db, child, parent).await.unwrap();
    }
    let outcomes = async |number: i64| -> Vec<(String, Value)> {
        let (ticket, _) = whole(&desk.admin, number).await;
        let deadlines = ticket["deadlines"].as_array().unwrap().iter();
        let mut told: Vec<(String, Value)> = deadlines
            .map(|d| (d["kind"].as_str().unwrap().to_owned(), d["state"].clone()))
            .collect();
        told.sort_by(|a, b| a.0.cmp(&b.0));
        told
    };
    let both = |first: &str, solution: &str| {
        vec![
            ("first_response".to_owned(), json!(first)),
            ("solution".to_owned(), json!(solution)),
        ]
    };
    // Due at 14:00 in Rome, that instant included.
    desk.at("2026-03-02T13:00:00Z");
    desk.admin.solves(phone, "As said on the phone.").await;
    assert_eq!(outcomes(phone).await, both("met", "met"));
    let body = json!({"body": "Mail works again."});
    desk.admin
        .does(
            "POST",
            &uri(parent, "resolve-children"),
            body,
            StatusCode::OK,
        )
        .await;
    assert_eq!(outcomes(first).await, both("met", "met"));
    assert_eq!(
        outcomes(second).await,
        both("met", "met"),
        "read on another"
    );
    desk.at("2026-03-02T13:00:01Z");
    desk.admin.solves(late, "Restart it.").await;
    assert_eq!(outcomes(late).await, both("missed", "met"));

    // Every figure counts the four as replied to, once each, their history being whole.
    sqlx::query("UPDATE _sqlx_migrations SET installed_on = '2020-01-01T09:00:00Z'")
        .execute(&desk.db)
        .await
        .unwrap();
    let period = "from=2026-03-01&to=2026-03-31&hours=clock";
    let times = desk
        .admin
        .get(&format!("/api/statistics/times?{period}"))
        .await;
    assert_eq!(times["first_response"]["tickets"], 4, "{times}");
    assert_eq!(times["single_reply"]["tickets"], 4, "{times}");
    assert_eq!(times["single_reply"]["of"], 4, "{times}");
    let (status, _, file) = desk
        .admin
        .download(&format!("/api/statistics/export?{period}"))
        .await;
    assert_eq!(status, StatusCode::OK);
    let file = String::from_utf8(file).unwrap();
    assert_eq!(
        file.matches(";met;").count() + file.matches(";missed;").count(),
        8,
        "{file}"
    );
    // Another time for the first response, 4 hours now, judges the four by the same replies.
    for (hours, met) in [(4, 3), (3, 0), (5, 4)] {
        let mut draft = office_hours();
        draft["times"]["normal"]["first_response"] = json!({"amount": hours, "unit": "hours"});
        let uri = format!("/api/slas/{sla}/what-if");
        let told = desk.admin.does("POST", &uri, draft, StatusCode::OK).await;
        let first = &told["first_response"];
        assert_eq!(
            (&first["was"]["met"], &first["was"]["of"]),
            (&json!(3), &json!(4))
        );
        assert_eq!(
            (&first["would_be"]["met"], &first["would_be"]["of"]),
            (&json!(met), &json!(4)),
            "{hours} hours"
        );
    }
}

/// Where no mail is sent a ticket with a requester is not resolved, and the refusal says what to set;
/// one with nobody to reply to is, with a note.
#[sqlx::test]
async fn without_a_sender_a_ticket_with_a_requester_says_that_mail_is_missing(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.ada_writes().await;
    let no_sender = AppState {
        sender: None,
        ..desk.state.clone()
    };
    let mute = agent_with(
        &desk.db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::All,
    )
    .await
    .in_state(no_sender);
    let (status, answer) = replies(&mute, number, "Restart it.", "resolved").await;
    assert_eq!(status, REFUSED);
    assert_eq!(
        answer["error"],
        "Sending mail is not configured on this help desk: whoever installs it sets HD_MAIL_FROM \
         and HD_SMTP_URL."
    );
    assert_eq!(state(&desk.admin, number).await, "open");
    let nobodys = opened(&desk, desk.brightfield, None).await;
    assert_eq!(notes(&mute, nobodys, "Replaced it.").await.0, CREATED);
    assert_eq!(state(&desk.admin, nobodys).await, "resolved");
}
