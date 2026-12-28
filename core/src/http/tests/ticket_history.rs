//! The ticket's history (docs/domain-rules.md, "Tickets"): every change of its state, its priority
//! and its customer, by whichever way it is made, with its instant and who or what made it, as
//! agents read it, newest first; kept as it was written, and filled at the upgrade from the changes
//! of state recorded for the add-ons.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use uuid::Uuid;

use super::portal_messages::{e_mail, e_mail_by};
use super::ticket_turns::{at, instant, ticket_there_was};
use super::{ADA, Client, addon, agent_with};
use crate::addons::{PROPOSALS_WRITE, TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The history of ticket `number` as `agent` reads it, newest first.
pub(super) async fn history(agent: &Client, number: i64) -> Vec<Value> {
    let read = agent.get(&format!("/api/tickets/{number}/history")).await;
    let changes = read.as_array().unwrap().clone();
    let instants: Vec<_> = changes.iter().map(|c| instant(&c["at"])).collect();
    assert!(instants.is_sorted_by(|a, b| a >= b), "newest first: {read}");
    changes
}

/// What changed and who made it, for each of `changes`.
pub(super) fn told(changes: &[Value]) -> Vec<(Value, Value)> {
    changes
        .iter()
        .map(|c| (c["change"].clone(), c["made_by"].clone()))
        .collect()
}

/// A change of state; one to Waiting is for the customer, as [`Client::moves`] and replies make it.
pub(super) fn state(old: &str, new: &str) -> Value {
    let reason = (new == "waiting").then_some("customer");
    json!({"kind": "state", "old": old, "new": new, "waiting_reason": reason, "agreed_date": null})
}

/// A change to Waiting made before reasons were asked for.
fn waiting_with_no_reason() -> Value {
    json!({"kind": "state", "old": "open", "new": "waiting",
           "waiting_reason": null, "agreed_date": null})
}

fn priority(old: &str, new: &str) -> Value {
    json!({"kind": "priority", "old": old, "new": new})
}

pub(super) fn moved((old, old_name): (Uuid, &str), (new, new_name): (Uuid, &str)) -> Value {
    json!({"kind": "customer", "old": {"id": old, "name": old_name},
           "new": {"id": new, "name": new_name}})
}

/// The change was made by the agent of `client`, whose name is `name`.
pub(super) fn by(client: &Client, name: &str) -> Value {
    json!({"kind": "agent", "agent": {"id": client.agent, "name": name}})
}

/// The change was made by the last message received on ticket `number`.
async fn by_the_last_message(agent: &Client, number: i64) -> Value {
    let ticket = agent.get(&format!("/api/tickets/{number}")).await;
    let timeline = ticket["timeline"].as_array().unwrap();
    let mut received = timeline.iter().filter(|e| e["direction"] == "inbound");
    json!({"kind": "message", "message_id": received.next_back().unwrap()["id"]})
}

/// Sends `body` to `uri` as `client`, which opens a ticket; its number.
pub(super) async fn opened(client: &Client, uri: &str, body: Value) -> i64 {
    let answer = client.does("POST", uri, body, StatusCode::CREATED).await;
    answer["number"].as_i64().unwrap()
}

/// `assistant` proposes `proposal`, which `agent` accepts.
async fn accepts(agent: &Client, assistant: &Client, proposal: Value) {
    let uri = "/api/addon/proposals";
    let made = assistant
        .does("POST", uri, proposal, StatusCode::CREATED)
        .await;
    let uri = format!("/api/proposals/{}/accept", made["id"].as_str().unwrap());
    agent.does("POST", &uri, json!({}), StatusCode::OK).await;
}

/// The agent replies on ticket `number`, which goes to the state `then`, or stays as replies
/// leave it.
async fn replies(agent: &Client, number: i64, then: Option<&str>) {
    let uri = format!("/api/tickets/{number}/replies");
    let mut body = json!({"body": "Restart it."});
    if let Some(then) = then {
        body["then"] = json!(then);
    }
    agent.does("POST", &uri, body, StatusCode::ACCEPTED).await;
}

/// Every way a ticket's state changes is in its history, with who or what made it: an agent by
/// hand, with a reply or by attaching a message from the inbox, by hand or by accepting a
/// proposal; and a requester's message, by e-mail or from the portal, which reopens it. What
/// changes no state writes nothing: a new ticket, a note, a message on an open ticket, an automatic
/// one, the state it has already, and a change refused.
#[sqlx::test]
async fn every_change_of_state_is_in_the_history(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;
    let number = e_mail(&db, ADA, "Ada Fenwright", "Printer jams", None).await;
    let first: String = sqlx::query_scalar("SELECT rfc_message_id FROM messages")
        .fetch_one(&db)
        .await
        .unwrap();
    let first = format!("<{first}>");
    let marco = || by(&agent, "marco");

    ada.writes_in_the_portal(number).await;
    agent.moves(number, "open").await;
    let note = json!({"body": "Asked the supplier."});
    let uri = format!("/api/tickets/{number}/notes");
    agent.does("POST", &uri, note, StatusCode::CREATED).await;
    assert_eq!(history(&agent, number).await, Vec::<Value>::new());

    let mut expected = Vec::new();
    agent.moves(number, "waiting").await;
    expected.push((state("open", "waiting"), marco()));
    e_mail(&db, ADA, "Ada Fenwright", "Re: Printer jams", Some(&first)).await;
    let message = by_the_last_message(&agent, number).await;
    expected.push((state("waiting", "open"), message));
    replies(&agent, number, None).await;
    expected.push((state("open", "waiting"), marco()));
    ada.writes_in_the_portal(number).await;
    let message = by_the_last_message(&agent, number).await;
    expected.push((state("waiting", "open"), message));
    replies(&agent, number, Some("resolved")).await;
    expected.push((state("open", "resolved"), marco()));

    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let uri = format!("/api/inbox/{message}/attach");
    let to = json!({"ticket_number": number});
    agent.does("POST", &uri, to.clone(), DONE).await;
    expected.push((state("resolved", "open"), marco()));
    agent.moves(number, "resolved").await;
    expected.push((state("open", "resolved"), marco()));
    let assistant = addon(&db, &agent, "assistant", &[PROPOSALS_WRITE]).await;
    let message = testing::inbox_message(&db, "visitor@elsewhere.test").await;
    let attach = json!({
        "message_id": message,
        "content": {"kind": "triage", "action": "attach", "ticket_number": number},
        "rationale": "It names the ticket.",
    });
    accepts(&agent, &assistant, attach).await;
    expected.push((state("resolved", "open"), marco()));

    // A reply that leaves the ticket as it is, and an answer on a ticket that is open.
    replies(&agent, number, Some("open")).await;
    e_mail(&db, ADA, "Ada Fenwright", "Re: Printer jams", Some(&first)).await;
    agent.moves(number, "closed").await;
    expected.push((state("open", "resolved"), marco()));
    expected.push((state("resolved", "closed"), marco()));
    let uri = format!("/api/tickets/{number}/state");
    let reopen = json!({"state": "open"});
    agent.does("PUT", &uri, reopen, StatusCode::CONFLICT).await;

    expected.reverse();
    assert_eq!(told(&history(&agent, number).await), expected);
}

/// Resolving the children of a parent is in the history of each child, the one written to and the
/// one with nobody to write to, and not in the parent's, which stays as it is.
#[sqlx::test]
async fn resolving_the_children_is_in_the_history_of_each(db: PgPool) {
    let agent = Client::new(&db).await;
    let own = testing::help_desk(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let parent = testing::ticket(&db, own, None, "<outage@northgate.test>").await;
    let hers = testing::ticket(&db, brightfield, Some(ada), "<a@brightfield.test>").await;
    let nobodys = testing::ticket(&db, oakmont, None, "<o@oakmont.test>").await;
    testing::message_from(&db, hers, ADA).await;
    for child in [hers, nobodys] {
        testing::attach(&db, child, parent).await.unwrap();
    }
    agent.moves(nobodys, "waiting").await;

    let uri = format!("/api/tickets/{parent}/resolve-children");
    let body = json!({"body": "It is mended."});
    agent.does("POST", &uri, body, StatusCode::OK).await;
    let marco = by(&agent, "marco");
    assert_eq!(
        told(&history(&agent, hers).await),
        [(state("open", "resolved"), marco.clone())]
    );
    assert_eq!(
        told(&history(&agent, nobodys).await),
        [
            (state("waiting", "resolved"), marco.clone()),
            (state("open", "waiting"), marco)
        ]
    );
    assert_eq!(history(&agent, parent).await, Vec::<Value>::new());
}

/// An add-on that resolves its ticket made the change, by its name and the display name it gave;
/// resolving it again changes nothing.
#[sqlx::test]
async fn an_addon_resolving_its_ticket_is_in_the_history(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = addon(&db, &agent, "watchtower", &[TICKETS_WRITE]).await;
    let body = json!({"customer_id": brightfield, "title": "Disk full"});
    let number = opened(&watchtower, "/api/addon/tickets", body).await;
    let uri = format!("/api/addon/tickets/{number}/resolve");
    for _ in 0..2 {
        watchtower.does("POST", &uri, json!({}), DONE).await;
    }
    let made_by = |display_name: Value| json!({"kind": "addon", "addon": "watchtower", "display_name": display_name});
    let resolved = state("open", "resolved");
    assert_eq!(
        told(&history(&agent, number).await),
        [(resolved.clone(), made_by(Value::Null))]
    );
    sqlx::query("UPDATE addons SET display_name = 'Watch Tower'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        told(&history(&agent, number).await),
        [(resolved, made_by(json!("Watch Tower")))]
    );
}

/// A change of priority is in the history, by hand or by accepting a proposal, whose acceptance is
/// the agent's; the priority the ticket has already, given again, is not, and nor is the one it is
/// opened with.
#[sqlx::test]
async fn every_change_of_priority_is_in_the_history(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = addon(&db, &agent, "watchtower", &[TICKETS_WRITE]).await;
    let body = json!({"customer_id": brightfield, "title": "Disk full", "priority": "high"});
    let number = opened(&watchtower, "/api/addon/tickets", body).await;
    let uri = format!("/api/tickets/{number}/priority");
    for _ in 0..2 {
        let urgent = json!({"priority": "urgent"});
        agent.does("PUT", &uri, urgent, DONE).await;
    }
    let assistant = addon(&db, &agent, "assistant", &[PROPOSALS_WRITE]).await;
    let proposal = json!({
        "ticket_number": number,
        "content": {"kind": "priority", "priority": "low"},
        "rationale": "The disk is a spare one.",
    });
    accepts(&agent, &assistant, proposal).await;
    let expected = [
        (priority("urgent", "low"), by(&agent, "marco")),
        (priority("high", "urgent"), by(&agent, "marco")),
    ];
    assert_eq!(told(&history(&agent, number).await), expected);

    agent.moves_as_before(number, "closed").await;
    let high = json!({"priority": "high"});
    agent.does("PUT", &uri, high, StatusCode::CONFLICT).await;
    assert_eq!(told(&history(&agent, number).await)[1..], expected);
}

/// A move to another customer is in the history of every ticket that moves: the ticket moved alone,
/// all of a requester's tickets when the requester moves along or is moved from their page, closed
/// ones included. A move refused is not.
#[sqlx::test]
async fn every_move_is_in_the_history(db: PgPool) {
    let agent = Client::new(&db).await;
    let bright = (testing::customer(&db, "Brightfield").await, "Brightfield");
    let oak = (testing::customer(&db, "Oakmont").await, "Oakmont");
    let ada = testing::requester(&db, bright.0, ADA).await;
    let closed = testing::ticket(&db, bright.0, Some(ada), "<1@brightfield.test>").await;
    let open = testing::ticket(&db, bright.0, Some(ada), "<2@brightfield.test>").await;
    let alone = testing::ticket(&db, bright.0, Some(ada), "<3@brightfield.test>").await;
    agent.moves_as_before(closed, "closed").await;
    let marco = || by(&agent, "marco");
    let move_ticket = async |number: i64, to: Uuid, requester: &str, answer: StatusCode| {
        let uri = format!("/api/tickets/{number}/customer");
        let body = json!({"customer_id": to, "requester": requester});
        agent.does("PUT", &uri, body, answer).await;
    };

    move_ticket(alone, oak.0, "remove", StatusCode::OK).await;
    assert_eq!(
        told(&history(&agent, alone).await),
        [(moved(bright, oak), marco())]
    );
    move_ticket(alone, oak.0, "remove", StatusCode::CONFLICT).await;
    move_ticket(open, oak.0, "move", StatusCode::OK).await;
    let uri = format!("/api/requesters/{ada}/move");
    let back = json!({"customer_id": bright.0});
    agent.does("POST", &uri, back, StatusCode::OK).await;
    let both = [(moved(oak, bright), marco()), (moved(bright, oak), marco())];
    assert_eq!(told(&history(&agent, open).await), both);
    let of_closed = told(&history(&agent, closed).await);
    assert_eq!(of_closed[..2], both);
    assert_eq!(of_closed[2..], [(state("open", "closed"), marco())]);
    assert_eq!(told(&history(&agent, alone).await).len(), 1);
}

/// The opening of a ticket, what is written on it and its history go by the core's clock, whatever
/// opens the ticket: a day later by that clock, each is a day later. The message that opens one in
/// the portal has the instant of its opening, so that a reply goes where it was written from.
#[sqlx::test]
async fn the_opening_and_the_history_go_by_the_core_s_clock(db: PgPool) {
    let agent = Client::new(&db).await;
    let state_now = agent.state.clone();
    let clock = state_now.clock.clone();
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(state_now.clone());
    let names = json!({"names": {"en": "Hardware", "it": "Hardware"}});
    let topic = agent
        .does("POST", "/api/topics", names, StatusCode::CREATED)
        .await;
    let watchtower = addon(&db, &agent, "watchtower", &[TICKETS_WRITE])
        .await
        .in_state(state_now);

    clock.advance(30 * DAY);
    let since = clock.now();
    let by_mail = e_mail_by(&clock, &db, ADA, "Ada Fenwright", "Printer jams", None).await;
    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let uri = format!("/api/inbox/{message}/ticket");
    let from_the_inbox = opened(&agent, &uri, json!({"customer_id": brightfield})).await;
    let body =
        json!({"title": "Scanner offline", "message": "Since noon.", "topic_id": topic["id"]});
    let in_the_portal = opened(&ada, "/api/portal/tickets", body).await;
    let body =
        json!({"customer_id": brightfield, "title": "Disk full", "description": "At 03:10."});
    let by_addon = opened(&watchtower, "/api/addon/tickets", body).await;
    let body = json!({"customer_id": brightfield, "title": "VPN down", "note": "On the phone.",
                      "requester_email": ADA});
    let by_hand = opened(&agent, "/api/tickets", body).await;
    let ticket = async |number: i64| agent.get(&format!("/api/tickets/{number}")).await;
    let expected_from = |instant: OffsetDateTime, from: OffsetDateTime, what: &str| {
        assert!(
            instant >= from - Duration::from_millis(1),
            "{what}: {instant} from {from}"
        );
        assert!(instant <= clock.now(), "{what}: {instant}");
    };
    for number in [by_mail, from_the_inbox, in_the_portal, by_addon, by_hand] {
        let read = ticket(number).await;
        let opening = instant(&read["created_at"]);
        expected_from(opening, since, "the opening");
        assert_eq!(instant(&read["turn_since"]), opening, "ticket {number}");
        let written = read["timeline"].as_array().unwrap();
        assert_eq!(written.len(), 1, "{read}");
        if number != from_the_inbox {
            assert_eq!(instant(&written[0]["created_at"]), opening, "{read}");
        }
    }
    assert_eq!(ticket(in_the_portal).await["requester"]["reply_to"], ADA);

    clock.advance(DAY);
    let a_day_later = clock.now();
    replies(&agent, in_the_portal, None).await;
    let urgent = json!({"priority": "urgent"});
    let uri = format!("/api/tickets/{in_the_portal}/priority");
    agent.does("PUT", &uri, urgent, DONE).await;
    ada.writes_in_the_portal(in_the_portal).await;
    let changes = history(&agent, in_the_portal).await;
    assert_eq!(changes.len(), 3, "{changes:?}");
    for change in &changes {
        expected_from(instant(&change["at"]), a_day_later, "a change");
    }
    let read = ticket(in_the_portal).await;
    assert_eq!(instant(&read["turn_since"]), instant(&changes[0]["at"]));
    let written = read["timeline"].as_array().unwrap();
    // The reply and the change of state it made are of one instant, and so are the message and the
    // return to Open.
    assert_eq!(
        instant(&written[1]["created_at"]),
        instant(&changes[2]["at"])
    );
    assert_eq!(
        instant(&written[2]["created_at"]),
        instant(&changes[0]["at"])
    );
}

/// The instants on a ticket never go back, though the clocks of two replicas of the core differ:
/// what the one that is behind writes on it, a note, a reply, a message by e-mail or from the portal,
/// or changes of it comes just after the last thing there is, and so does the turn it starts. A
/// reply and the change of state it makes have one instant, and so do a message and the one it
/// makes. The ticket did not change before it was opened either.
#[sqlx::test]
async fn the_instants_on_a_ticket_do_not_go_back(db: PgPool) {
    let behind = Client::new(&db).await;
    let ahead = Client::with_role(&db, "lin@northgate.test", role(&db).await).await;
    ahead.state.clock.advance(DAY);
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(behind.state.clone());
    let clock = &ahead.state.clock;
    let number = e_mail_by(clock, &db, ADA, "Ada Fenwright", "VPN down", None).await;
    let first: String = sqlx::query_scalar("SELECT rfc_message_id FROM messages")
        .fetch_one(&db)
        .await
        .unwrap();
    let ticket = async || behind.get(&format!("/api/tickets/{number}")).await;
    let opened = ticket().await;
    assert!(instant(&opened["updated_at"]) >= instant(&opened["created_at"]));

    let note = json!({"body": "Asked the supplier."});
    let notes = format!("/api/tickets/{number}/notes");
    behind
        .does("POST", &notes, note.clone(), StatusCode::CREATED)
        .await;
    replies(&behind, number, None).await;
    ada.writes_in_the_portal(number).await;
    replies(&behind, number, None).await;
    let (clock, first) = (&behind.state.clock, format!("<{first}>"));
    e_mail_by(
        clock,
        &db,
        ADA,
        "Ada Fenwright",
        "Re: VPN down",
        Some(&first),
    )
    .await;
    ahead.does("POST", &notes, note, StatusCode::CREATED).await;
    behind.moves(number, "waiting").await;

    let read = ticket().await;
    let timeline = read["timeline"].as_array().unwrap();
    let kinds: Vec<_> = timeline
        .iter()
        .map(|e| e["direction"].as_str().unwrap_or("note"))
        .collect();
    let expected = [
        "inbound", "note", "outbound", "inbound", "outbound", "inbound", "note",
    ];
    assert_eq!(kinds, expected);
    let written: Vec<_> = timeline.iter().map(|e| instant(&e["created_at"])).collect();
    assert!(written.is_sorted_by(|a, b| a < b), "{written:?}");
    let mut changed: Vec<_> = history(&behind, number)
        .await
        .iter()
        .map(|c| instant(&c["at"]))
        .collect();
    changed.reverse();
    assert_eq!(changed[..4], written[2..6]);
    assert!(changed[4] > written[6]);
    assert_eq!(instant(&read["turn_since"]), changed[4]);

    // Moved with its requester, by the replica that is behind.
    let oakmont = testing::customer(&db, "Oakmont").await;
    let uri = format!("/api/tickets/{number}/customer");
    let to = json!({"customer_id": oakmont, "requester": "move"});
    behind.does("PUT", &uri, to, StatusCode::OK).await;
    let moved = history(&behind, number).await;
    assert_eq!(moved.len(), 6);
    assert!(instant(&moved[0]["at"]) >= changed[4]);
}

/// So with what is written on several tickets or by others than an agent on one: by a replica that
/// is behind, an announcement comes after the last thing on its parent, an attached message reopens
/// its ticket and an add-on resolves its own after the last thing there, and the children of a
/// parent are resolved after what each has, the parent's announcements it lists included, the
/// message each gets at the instant of its change.
#[sqlx::test]
async fn announcements_children_and_add_ons_do_not_go_back_either(db: PgPool) {
    let behind = Client::new(&db).await;
    let ahead = Client::with_role(&db, "lin@northgate.test", role(&db).await).await;
    ahead.state.clock.advance(DAY);
    let own = testing::help_desk(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    crate::key_requesters::mark(&db, ada, None).await.unwrap();
    let clock = &ahead.state.clock;
    let child = e_mail_by(clock, &db, ADA, "Ada Fenwright", "No mail", None).await;
    let outage = json!({"customer_id": own, "title": "Mail is down"});
    let parent = opened(&ahead, "/api/tickets", outage).await;
    testing::attach(&db, child, parent).await.unwrap();
    // The instants of what the timeline of `number` holds, which must follow one another.
    let written = async |number: i64| {
        let ticket = behind.get(&format!("/api/tickets/{number}")).await;
        let timeline = ticket["timeline"].as_array().unwrap().iter();
        let written: Vec<_> = timeline.map(|e| instant(&e["created_at"])).collect();
        assert!(instant(&ticket["created_at"]) <= written[0], "{ticket}");
        assert!(written.is_sorted_by(|a, b| a < b), "{ticket}");
        written
    };
    let last_change = async |number: i64| instant(&history(&behind, number).await[0]["at"]);

    let uri = format!("/api/tickets/{parent}/announcements");
    for (by, body) in [(&ahead, "We are on it."), (&behind, "Still down.")] {
        by.does("POST", &uri, json!({"body": body}), StatusCode::CREATED)
            .await;
    }
    let announced = written(parent).await;
    assert_eq!(announced.len(), 2);

    ahead.moves(child, "waiting").await;
    let waiting = last_change(child).await;
    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let uri = format!("/api/inbox/{message}/attach");
    behind
        .does("POST", &uri, json!({"ticket_number": child}), DONE)
        .await;
    assert!(last_change(child).await > waiting);

    // The last thing the child lists is now its parent's.
    ahead.state.clock.advance(DAY);
    let uri = format!("/api/tickets/{parent}/announcements");
    let last = json!({"body": "Nearly there."});
    ahead.does("POST", &uri, last, StatusCode::CREATED).await;
    let uri = format!("/api/tickets/{parent}/resolve-children");
    let mended = json!({"body": "It is mended."});
    behind.does("POST", &uri, mended, StatusCode::OK).await;
    let resolved = last_change(child).await;
    assert!(resolved > written(parent).await[2]);
    let ticket = behind.get(&format!("/api/tickets/{child}")).await;
    let reply = ticket["timeline"].as_array().unwrap().last().unwrap();
    assert_eq!(reply["direction"], "outbound", "{ticket}");
    assert_eq!(instant(&reply["created_at"]), resolved);

    let watchtower = addon(&db, &behind, "watchtower", &[TICKETS_WRITE]).await;
    let watchtower = watchtower.in_state(ahead.state.clone());
    let body = json!({"customer_id": brightfield, "title": "Disk full"});
    let number = opened(&watchtower, "/api/addon/tickets", body).await;
    let watchtower = watchtower.in_state(behind.state.clone());
    let uri = format!("/api/addon/tickets/{number}/resolve");
    watchtower.does("POST", &uri, json!({}), DONE).await;
    let ticket = behind.get(&format!("/api/tickets/{number}")).await;
    assert!(last_change(number).await > instant(&ticket["created_at"]));
}

/// The Administrator role.
async fn role(db: &PgPool) -> Uuid {
    sqlx::query_scalar("SELECT id FROM roles WHERE is_administrator")
        .fetch_one(db)
        .await
        .unwrap()
}

/// Who reads the history: an agent, whatever their role, of the tickets of their customers. To a
/// limited agent the customer a ticket moved from, or through, has no name when it is outside their
/// access. Add-ons and requesters have no way to it, and nothing of it is in what they read.
#[sqlx::test]
async fn the_history_is_for_agents_within_their_customer_access(db: PgPool) {
    let agent = Client::new(&db).await;
    let bright = (testing::customer(&db, "Brightfield").await, "Brightfield");
    let oak = (testing::customer(&db, "Oakmont").await, "Oakmont");
    let fern = (testing::customer(&db, "Fernhill").await, "Fernhill");
    let ada = testing::requester(&db, bright.0, ADA).await;
    let hers = testing::ticket(&db, bright.0, Some(ada), "<1@brightfield.test>").await;
    agent.moves(hers, "waiting").await;
    let travelled = testing::ticket(&db, oak.0, None, "<2@oakmont.test>").await;
    for to in [fern.0, bright.0] {
        let uri = format!("/api/tickets/{travelled}/customer");
        let body = json!({"customer_id": to, "requester": "remove"});
        agent.does("PUT", &uri, body, StatusCode::OK).await;
    }

    let access = CustomerAccess::Only([bright.0, fern.0].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &access).await;
    let marco = by(&agent, "marco");
    assert_eq!(
        told(&history(&limited, hers).await),
        [(state("open", "waiting"), marco.clone())]
    );
    let from_nowhere = json!({"kind": "customer", "old": null,
                              "new": {"id": fern.0, "name": "Fernhill"}});
    assert_eq!(
        told(&history(&limited, travelled).await),
        [
            (moved(fern, bright), marco.clone()),
            (from_nowhere, marco.clone())
        ]
    );
    assert_eq!(
        told(&history(&agent, travelled).await),
        [
            (moved(fern, bright), marco.clone()),
            (moved(oak, fern), marco)
        ]
    );
    let access = CustomerAccess::Only([oak.0].into());
    let elsewhere = agent_with(&db, "kim@northgate.test", &[], &access).await;
    let nowhere = StatusCode::NOT_FOUND;
    let refused = json!({"error": "Ticket not found."});
    for (who, number) in [
        (&elsewhere, hers),
        (&elsewhere, travelled),
        (&agent, 999),
        (&limited, 999),
    ] {
        let uri = format!("/api/tickets/{number}/history");
        assert_eq!(
            who.call("GET", &uri, None).await,
            (nowhere, refused.clone())
        );
    }

    let requester = Client::requester(&db, ADA).await;
    let reader = addon(&db, &agent, "reader", &[TICKETS_READ]).await;
    let of_agents = format!("/api/tickets/{hers}/history");
    for (who, own) in [
        (&requester, format!("/api/portal/tickets/{hers}")),
        (&reader, format!("/api/addon/tickets/{hers}")),
    ] {
        let (status, _) = who.call("GET", &of_agents, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = who.call("GET", &format!("{own}/history"), None).await;
        assert_eq!(status, nowhere);
        assert_eq!(who.get(&own).await.get("history"), None);
    }
}

/// The database keeps the history also when the code is bypassed: a change of a ticket's state,
/// priority, customer or assignee that writes no row of it is refused as it is saved, the customer that
/// follows the requester's included; a row says one change, of one maker, but for an assignee lost with
/// no agent's doing; and none is changed or deleted.
#[sqlx::test]
async fn the_database_keeps_the_history(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let number = testing::ticket(&db, brightfield, Some(ada), "<1@brightfield.test>").await;
    agent.moves(number, "waiting").await;
    let before = history(&agent, number).await;
    // What refuses `statement`, by name.
    let refused = async |statement: String| {
        let result = sqlx::raw_sql(sqlx::AssertSqlSafe(statement.clone()))
            .execute(&db)
            .await;
        let error = result.expect_err(&statement);
        let error = error.as_database_error().unwrap();
        error.constraint().unwrap_or(error.message()).to_owned()
    };

    for change in [
        "UPDATE tickets SET state = 'open', waiting_reason = NULL",
        "UPDATE tickets SET priority = 'high'",
        &format!("UPDATE tickets SET customer_id = '{oakmont}', requester_id = NULL"),
        &format!("UPDATE requesters SET customer_id = '{oakmont}'"),
        "UPDATE tickets SET waiting_reason = 'third_party'",
        "UPDATE tickets SET waiting_reason = 'agreed_intervention', agreed_date = '2027-06-29'",
        &format!("UPDATE tickets SET assignee_id = '{}'", agent.agent),
        // Not to be mended before the end, nor with a row from another value than the ticket has.
        "UPDATE tickets SET state = 'open', waiting_reason = NULL;
         UPDATE tickets SET state = 'waiting', waiting_reason = 'customer'",
        &format!(
            "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state, agent_id)
             SELECT id, now(), 'open', 'resolved', '{}' FROM tickets;
             UPDATE tickets SET state = 'resolved', waiting_reason = NULL",
            agent.agent
        ),
    ] {
        let why = refused(change.to_owned()).await;
        assert_eq!(why, "tickets_changes_are_in_their_history", "{change}");
    }
    let kept = "a ticket's history is never changed";
    for change in [
        "UPDATE ticket_history SET changed_at = now()",
        "DELETE FROM ticket_history",
        "TRUNCATE ticket_history",
    ] {
        let why = refused(change.to_owned()).await;
        assert!(why.starts_with(kept), "{change}: {why}");
    }
    let row = |columns: &str, values: &str| {
        format!(
            "INSERT INTO ticket_history (ticket_id, changed_at, {columns})
             SELECT id, now(), {values} FROM tickets"
        )
    };
    let marco = agent.agent;
    for (columns, values, constraint) in [
        (
            "agent_id",
            format!("'{marco}'"),
            "ticket_history_is_a_change",
        ),
        (
            "old_state, new_state, old_priority, new_priority, agent_id",
            format!("'open', 'waiting', 'low', 'high', '{marco}'"),
            "ticket_history_one_change",
        ),
        (
            "new_state, agent_id",
            format!("'waiting', '{marco}'"),
            "ticket_history_one_change",
        ),
        (
            "old_state, new_state, agent_id",
            format!("'open', 'open', '{marco}'"),
            "ticket_history_is_a_change",
        ),
        (
            "old_state, new_state",
            "'open', 'waiting'".to_owned(),
            "ticket_history_one_maker",
        ),
        (
            "old_waiting_reason, new_waiting_reason, agent_id",
            format!("'customer', 'customer', '{marco}'"),
            "ticket_history_is_a_change",
        ),
        (
            "old_waiting_reason, agent_id",
            format!("'customer', '{marco}'"),
            "ticket_history_one_change",
        ),
        (
            "old_state, new_state, new_waiting_reason, agent_id",
            format!("'waiting', 'open', 'customer', '{marco}'"),
            "ticket_history_one_change",
        ),
        (
            "old_waiting_reason, new_waiting_reason, agent_id",
            format!("'customer', 'agreed_intervention', '{marco}'"),
            "ticket_history_agreed_intervention_has_its_date",
        ),
        (
            "old_assignee_id, new_assignee_id, agent_id",
            format!("'{marco}', '{marco}', '{marco}'"),
            "ticket_history_is_a_change",
        ),
        (
            "new_assignee_id, old_priority, new_priority, agent_id",
            format!("'{marco}', 'low', 'high', '{marco}'"),
            "ticket_history_one_change",
        ),
        // Nobody makes a change that somebody asks for, or a move.
        (
            "new_assignee_id",
            format!("'{marco}'"),
            "ticket_history_one_maker",
        ),
        (
            "old_assignee_id, unassigned_because",
            format!("'{marco}', 'ticket_moved'"),
            "ticket_history_one_maker",
        ),
        (
            "old_assignee_id, unassigned_because",
            format!("'{marco}', 'customer_access_changed'"),
            "ticket_history_one_maker",
        ),
        (
            "new_assignee_id, unassigned_because, agent_id",
            format!("'{marco}', 'agent_deactivated', '{marco}'"),
            "ticket_history_why_a_ticket_lost_its_assignee",
        ),
    ] {
        let why = refused(row(columns, &values)).await;
        assert_eq!(why, constraint, "{columns}");
    }
    assert_eq!(history(&agent, number).await, before);
}

/// The upgrade from release 0.13.0 fills the history from the changes of state recorded for the
/// add-ons, oldest first whatever the order they were stored in, each by the agent, the message or
/// the add-on that made it, a deactivated agent included. It invents nothing: a ticket without
/// recorded changes has no history, one recorded only from some moment on begins there, and
/// neither the priority a ticket has nor the customer it moved to is in it. A record that names no
/// ticket or no one there was is left out. Two changes made at the same moment, the second recorded
/// with the earlier instant, are in the order that leads to the state the ticket has; where none
/// does, the records stay in theirs. Changes made afterwards follow.
#[sqlx::test(migrations = false)]
async fn the_upgrade_fills_the_history_from_the_recorded_changes_of_state(db: PgPool) {
    let migrator = sqlx::migrate!();
    // The last migration of release 0.13.0.
    let mut migrations = migrator.iter();
    let released = migrations.find(|m| &*m.description == "ticket turns");
    migrator
        .run_to(released.unwrap().version, &db)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let omar = testing::agent(&db, "omar@northgate.test").await;
    let watchtower = testing::addon(&db, "watchtower").await;
    let ticket = async |state: &str| {
        ticket_there_was(&db, brightfield, Some(ada), "Printer jams", state, 20).await
    };
    let recorded = async |number: i64, old: &str, new: &str, by: &Value, hour: u8| {
        let data = json!({"ticket_number": number, "old_state": old, "new_state": new,
                          "changed_by": by});
        sqlx::query(
            "INSERT INTO events (id, kind, data, created_at)
             VALUES (gen_random_uuid(), 'ticket.state_changed', $1, $2::timestamptz)",
        )
        .bind(data)
        .bind(at(hour))
        .execute(&db)
        .await
        .unwrap();
    };
    let by_omar = json!({"kind": "agent", "agent": {"id": omar, "name": "Omar, as he was"}});
    let by_addon = json!({"kind": "addon", "addon": "watchtower"});

    let followed = ticket("resolved").await;
    let message: Uuid = sqlx::query_scalar(
        "INSERT INTO messages (id, ticket_id, direction, from_address, created_at)
         SELECT gen_random_uuid(), id, 'inbound', $2, $3::timestamptz FROM tickets
         WHERE number = $1 RETURNING id",
    )
    .bind(followed)
    .bind(ADA)
    .bind(at(10))
    .fetch_one(&db)
    .await
    .unwrap();
    let by_message = json!({"kind": "message", "message_id": message});
    // Stored in another order than they were made in.
    recorded(followed, "open", "resolved", &by_omar, 11).await;
    recorded(followed, "open", "waiting", &by_omar, 9).await;
    recorded(followed, "waiting", "open", &by_message, 10).await;
    // Waiting since before changes were recorded, and closed long before.
    let known_in_part = ticket("open").await;
    recorded(known_in_part, "waiting", "open", &by_omar, 12).await;
    let unknown = ticket("closed").await;
    // Moved to another customer, and made urgent, at some time.
    let moved_once = ticket_there_was(&db, oakmont, None, "Disk full", "resolved", 20).await;
    sqlx::query(
        "UPDATE tickets SET priority = 'urgent', opened_by_addon_id = $2 WHERE number = $1",
    )
    .bind(moved_once)
    .bind(watchtower.id)
    .execute(&db)
    .await
    .unwrap();
    recorded(moved_once, "open", "resolved", &by_addon, 13).await;
    // Made twice at the same moment as another change, whose transaction began before.
    let crossed = ticket("open").await;
    recorded(crossed, "open", "waiting", &by_omar, 9).await;
    recorded(crossed, "waiting", "open", &by_message, 10).await;
    recorded(crossed, "waiting", "open", &by_message, 11).await;
    recorded(crossed, "open", "waiting", &by_omar, 12).await;
    // Its state was changed past the core since: no order leads to it.
    let past_the_core = ticket("open").await;
    recorded(past_the_core, "open", "waiting", &by_omar, 9).await;
    recorded(past_the_core, "waiting", "open", &by_message, 10).await;
    recorded(past_the_core, "open", "resolved", &by_omar, 11).await;
    // What names a ticket or a maker there is not.
    recorded(9999, "open", "closed", &by_omar, 14).await;
    for nobody in [
        json!({"kind": "agent", "agent": {"id": Uuid::new_v4(), "name": "Nobody"}}),
        json!({"kind": "agent", "agent": {"id": "nobody", "name": "Nobody"}}),
        json!({"kind": "message", "message_id": "nothing"}),
        json!({"kind": "addon", "addon": "gone"}),
    ] {
        recorded(moved_once, "open", "resolved", &nobody, 15).await;
    }
    sqlx::query("UPDATE agents SET deactivated_at = now() WHERE id = $1")
        .bind(omar)
        .execute(&db)
        .await
        .unwrap();

    migrator.run(&db).await.unwrap();
    let agent = Client::new(&db).await;
    let omar = json!({"kind": "agent", "agent": {"id": omar, "name": "omar"}});
    let watchtower = json!({"kind": "addon", "addon": "watchtower", "display_name": null});
    for (number, expected) in [
        (
            followed,
            vec![
                (state("open", "resolved"), omar.clone(), 11),
                (state("waiting", "open"), by_message.clone(), 10),
                (waiting_with_no_reason(), omar.clone(), 9),
            ],
        ),
        (
            known_in_part,
            vec![(state("waiting", "open"), omar.clone(), 12)],
        ),
        (unknown, vec![]),
        (
            moved_once,
            vec![(state("open", "resolved"), watchtower, 13)],
        ),
        (
            past_the_core,
            vec![
                (state("open", "resolved"), omar.clone(), 11),
                (state("waiting", "open"), by_message.clone(), 10),
                (waiting_with_no_reason(), omar.clone(), 9),
            ],
        ),
        (
            crossed,
            vec![
                (state("waiting", "open"), by_message.clone(), 12),
                (waiting_with_no_reason(), omar.clone(), 12),
                (state("waiting", "open"), by_message, 10),
                (waiting_with_no_reason(), omar.clone(), 9),
            ],
        ),
    ] {
        let read = history(&agent, number).await;
        let read: Vec<_> = read
            .iter()
            .map(|c| (c["change"].clone(), c["made_by"].clone(), instant(&c["at"])))
            .collect();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|(change, by, hour)| (change, by, instant(&json!(at(hour)))))
            .collect();
        assert_eq!(read, expected, "ticket {number}");
    }

    // The history goes on from there, on the ticket with none too.
    agent.moves(known_in_part, "waiting").await;
    let since = history(&agent, known_in_part).await;
    assert_eq!(since[0]["change"], state("open", "waiting"));
    assert_eq!(since.len(), 2);
    let uri = format!("/api/tickets/{moved_once}/priority");
    let low = json!({"priority": "low"});
    agent.does("PUT", &uri, low, DONE).await;
    let since = history(&agent, moved_once).await;
    assert_eq!(since[0]["change"], priority("urgent", "low"));
    let uri = format!("/api/requesters/{ada}/move");
    let to = json!({"customer_id": oakmont});
    agent.does("POST", &uri, to, StatusCode::OK).await;
    let since = history(&agent, unknown).await;
    assert_eq!(since[0]["change"]["kind"], "customer");
    assert_eq!(since.len(), 1);
}
