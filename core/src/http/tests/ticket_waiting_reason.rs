//! What a ticket waits for (docs/domain-rules.md, "Tickets"; ADR 0020): a ticket is put in Waiting
//! only with a reason, and with the date when it needs one, which are read on the ticket, on its
//! row of the ticket list and in its history, by agents, on the ticket and in the list of the
//! portal, by who sees the ticket there, and in what add-ons are told of a change to Waiting, and
//! leave the ticket with Waiting.
//!
//! The test clock starts on Monday 2 March 2026 at 10:00 in Rome, 09:00 in UTC.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::portal_messages::e_mail_by;
use super::ticket_origin::opened;
use super::{ADA, Client, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::roles::Permission;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const REFUSED: StatusCode = StatusCode::CONFLICT;
const HOUR: Duration = Duration::from_secs(60 * 60);

/// A core on the test clock, with an Administrator signed in to it and a ticket of Ada's, of
/// Brightfield, that came by e-mail.
struct Desk {
    db: PgPool,
    clock: Clock,
    admin: Client,
    number: i64,
}

impl Desk {
    async fn new(db: PgPool) -> Desk {
        Desk::with_sla(db, None).await
    }

    /// With `sla` as the default SLA, which gives the ticket its deadlines.
    async fn with_sla(db: PgPool, sla: Option<Value>) -> Desk {
        let clock = Clock::test();
        let state = AppState {
            clock: clock.clone(),
            ..AppState::for_tests(&db)
        };
        let admin = Client::new(&db).await.in_state(state);
        if let Some(content) = sla {
            let body = json!({"name": "Standard", "content": content});
            let id = opened_sla(&admin, body).await;
            let uri = format!("/api/slas/{id}/default");
            admin.does("POST", &uri, json!({}), DONE).await;
        }
        let brightfield = testing::customer(&db, "Brightfield").await;
        testing::requester(&db, brightfield, ADA).await;
        let number = e_mail_by(&clock, &db, ADA, "Ada Fenwright", "Printer jams", None).await;
        Desk {
            admin,
            number,
            clock,
            db,
        }
    }

    /// The Administrator asks for the change `body` of the ticket's state, which is answered with
    /// `expected`.
    async fn asks(&self, body: Value, expected: StatusCode) -> Value {
        let uri = format!("/api/tickets/{}/state", self.number);
        self.admin.does("PUT", &uri, body, expected).await
    }

    async fn waits_for(&self, reason: &str) {
        self.asks(waiting(reason, Value::Null), DONE).await;
    }

    async fn waits_until(&self, day: &str) {
        self.asks(waiting(AGREED, json!(day)), DONE).await;
    }

    async fn replies(&self, then: Value) {
        let uri = format!("/api/tickets/{}/replies", self.number);
        let body = json!({"body": "Restart it.", "then": then});
        let accepted = StatusCode::ACCEPTED;
        self.admin.does("POST", &uri, body, accepted).await;
    }

    async fn ticket(&self) -> Value {
        let uri = format!("/api/tickets/{}", self.number);
        self.admin.get(&uri).await
    }

    /// The ticket's state, waiting reason and date as the ticket says them, and its row too.
    async fn stands(&self) -> (Value, Value, Value) {
        let ticket = self.ticket().await;
        let list = self.admin.get("/api/tickets").await;
        for field in ["state", "waiting_reason", "agreed_date"] {
            assert!(ticket.get(field).is_some(), "{field}: {ticket}");
            assert_eq!(list[0].get(field), ticket.get(field), "{field} of the row");
        }
        let of = |field: &str| ticket[field].clone();
        (of("state"), of("waiting_reason"), of("agreed_date"))
    }

    /// What changed on the ticket, newest first.
    async fn history(&self) -> Vec<Value> {
        let uri = format!("/api/tickets/{}/history", self.number);
        let read = self.admin.get(&uri).await;
        let changes = read.as_array().unwrap().iter();
        changes.map(|change| change["change"].clone()).collect()
    }
}

/// Makes the SLA `body` says; its id.
async fn opened_sla(admin: &Client, body: Value) -> String {
    let created = StatusCode::CREATED;
    let sla = admin.does("POST", "/api/slas", body, created).await;
    sla["id"].as_str().unwrap().to_owned()
}

const AGREED: &str = "agreed_intervention";

/// The change of a ticket's state to Waiting for `reason`, with the date `day` or null.
fn waiting(reason: &str, day: Value) -> Value {
    json!({"state": "waiting", "waiting_reason": reason, "agreed_date": day})
}

fn waits(reason: &str, day: Value) -> (Value, Value, Value) {
    (json!("waiting"), json!(reason), day)
}

/// A change of state in the history, with what the ticket waits for since.
fn state(old: &str, new: &str, reason: Value, day: Value) -> Value {
    json!({"kind": "state", "old": old, "new": new, "waiting_reason": reason, "agreed_date": day})
}

/// A change of what a waiting ticket waits for, in the history.
fn reason((old, old_day): (&str, Value), (new, new_day): (&str, Value)) -> Value {
    json!({"kind": "waiting_reason", "old": {"reason": old, "agreed_date": old_day},
           "new": {"reason": new, "agreed_date": new_day}})
}

/// A ticket waits for the customer, for a supplier or another third party, or for an intervention
/// agreed for a date, which the ticket, its row and its history say; one that leaves Waiting for
/// any other state, by hand or as its requester writes, in the portal or by e-mail, has no reason
/// and no date any more.
#[sqlx::test]
async fn a_ticket_waits_for_one_of_three_reasons(db: PgPool) {
    let desk = Desk::new(db).await;
    let ada = Client::requester(&desk.db, ADA).await;
    let ada = ada.in_state(desk.admin.state.clone());
    assert_eq!(
        desk.stands().await,
        (json!("open"), Value::Null, Value::Null)
    );
    let first: String = sqlx::query_scalar("SELECT rfc_message_id FROM messages")
        .fetch_one(&desk.db)
        .await
        .unwrap();
    let mut expected = Vec::new();
    for (why, day) in [
        ("customer", Value::Null),
        ("third_party", Value::Null),
        (AGREED, json!("2026-12-14")),
    ] {
        for by_e_mail in [false, true] {
            desk.asks(waiting(why, day.clone()), DONE).await;
            assert_eq!(desk.stands().await, waits(why, day.clone()));
            expected.insert(0, state("open", "waiting", json!(why), day.clone()));

            if by_e_mail {
                let (name, subject) = ("Ada Fenwright", "Re: Printer jams");
                let answers = Some(&*first);
                let joined = e_mail_by(&desk.clock, &desk.db, ADA, name, subject, answers).await;
                assert_eq!(joined, desk.number);
            } else {
                ada.writes_in_the_portal(desk.number).await;
            }
            assert_eq!(
                desk.stands().await,
                (json!("open"), Value::Null, Value::Null),
                "{why}, by e-mail: {by_e_mail}"
            );
            expected.insert(0, state("waiting", "open", Value::Null, Value::Null));
        }
    }
    assert_eq!(desk.history().await, expected);

    for left in ["open", "resolved", "closed"] {
        desk.waits_until("2026-12-14").await;
        desk.admin.moves_as_before(desk.number, left).await;
        assert_eq!(desk.stands().await, (json!(left), Value::Null, Value::Null));
        let last = &desk.history().await[0];
        assert_eq!(last, &state("waiting", left, Value::Null, Value::Null));
    }
}

/// A ticket is not put in Waiting without a reason, nor for an agreed intervention without its
/// date, nor is a waiting ticket left without them: each is refused with a sentence and a code, and
/// changes nothing. So is a reason, or a date, given where there is none to have, and a date that is
/// none.
#[sqlx::test]
async fn waiting_without_what_it_needs_is_refused(db: PgPool) {
    let desk = Desk::new(db).await;
    let only_waiting = "Only a waiting ticket has a waiting reason or the date of one.";
    let only_agreed = "Only an intervention agreed for a date has a date.";
    let no_day = "The date of an agreed intervention is written as year, month and day, such as \
                  2027-06-29, and is a day of the calendar.";
    let refused = [
        (
            json!({"state": "waiting"}),
            "A ticket is put in waiting only with a reason: say whether it waits for the customer, \
             for a supplier or another third party, or for an intervention agreed for a date.",
            json!("waiting_reason_missing"),
        ),
        (
            json!({"state": "waiting", "agreed_date": "2026-12-14"}),
            "A ticket is put in waiting only with a reason: say whether it waits for the customer, \
             for a supplier or another third party, or for an intervention agreed for a date.",
            json!("waiting_reason_missing"),
        ),
        (
            waiting(AGREED, Value::Null),
            "An intervention agreed for a date needs the date.",
            json!("agreed_date_missing"),
        ),
        (
            waiting(AGREED, json!("2026-03-01")),
            "The date of the agreed intervention is past: choose today or a later day.",
            json!("agreed_date_past"),
        ),
        (waiting(AGREED, json!("")), no_day, Value::Null),
        (waiting(AGREED, json!("14/12/2026")), no_day, Value::Null),
        (waiting(AGREED, json!("2027-02-29")), no_day, Value::Null),
        (
            waiting("customer", json!("2026-12-14")),
            only_agreed,
            Value::Null,
        ),
        (
            waiting("third_party", json!("2026-12-14")),
            only_agreed,
            Value::Null,
        ),
        (
            json!({"state": "resolved", "waiting_reason": "customer"}),
            only_waiting,
            Value::Null,
        ),
        (
            json!({"state": "open", "agreed_date": "2026-12-14"}),
            only_waiting,
            Value::Null,
        ),
    ];
    for already_waiting in [false, true] {
        if already_waiting {
            desk.waits_for("third_party").await;
        }
        let (before, history) = (desk.ticket().await, desk.history().await);
        for (body, sentence, code) in &refused {
            let answer = desk.asks(body.clone(), REFUSED).await;
            assert_eq!(answer["error"], *sentence, "{body}");
            assert_eq!(answer["code"], *code, "{body}");
        }
        let unknown = waiting("the weather", Value::Null);
        let answer = StatusCode::UNPROCESSABLE_ENTITY;
        desk.asks(unknown, answer).await;
        assert_eq!(desk.ticket().await, before);
        assert_eq!(desk.history().await, history);
    }
}

/// An intervention is agreed for today or later, and which day today is goes by the installation's
/// time zone: at 23:30 in UTC it is tomorrow in Rome already, and still today in New York.
#[sqlx::test]
async fn the_date_is_not_past_by_the_installation_s_time_zone(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.waits_until("2026-03-02").await;
    desk.clock.advance(14 * HOUR + HOUR / 2);
    let past = |answer: Value| assert_eq!(answer["code"], "agreed_date_past", "{answer}");
    // The date it has, which is past by now, is not to be given again either.
    past(
        desk.asks(waiting(AGREED, json!("2026-03-02")), REFUSED)
            .await,
    );
    desk.waits_until("2026-03-03").await;

    let settings = json!({"country": "IT", "time_zone": "America/New_York",
                          "deadlines_to_respect_percent": 90, "at_risk_below_percent": 25});
    let uri = "/api/sla-settings";
    desk.admin.does("PUT", uri, settings, DONE).await;
    past(
        desk.asks(waiting(AGREED, json!("2026-03-01")), REFUSED)
            .await,
    );
    desk.waits_until("2026-03-02").await;
    desk.waits_until("9999-12-31").await;
}

/// While the core does not know the installation's time zone, as after its database of time zones
/// changed, a date is refused with what to do, and a ticket waits for the other reasons as ever.
#[sqlx::test]
async fn a_date_needs_a_time_zone_the_core_knows(db: PgPool) {
    let desk = Desk::new(db).await;
    sqlx::query("UPDATE installation_settings SET time_zone = 'Europe/Atlantis'")
        .execute(&desk.db)
        .await
        .unwrap();
    let answer = desk
        .asks(waiting(AGREED, json!("2026-12-14")), REFUSED)
        .await;
    assert_eq!(
        answer["error"],
        "The help desk's time zone, Europe/Atlantis, is not one the core knows, so it cannot tell \
         what day it is: someone who manages SLAs has to set it again."
    );
    desk.waits_for("third_party").await;
}

/// A reply that leaves the ticket waiting, as one does unless the agent says otherwise, makes it
/// wait for the customer without being asked, whatever it waited for before; one that leaves it in
/// another state gives no reason.
#[sqlx::test]
async fn a_reply_that_leaves_the_ticket_waiting_waits_for_the_customer(db: PgPool) {
    let desk = Desk::new(db).await;
    let of_customer = || waits("customer", Value::Null);
    desk.replies(Value::Null).await;
    assert_eq!(desk.stands().await, of_customer());
    desk.replies(json!("waiting")).await;
    let to_waiting = state("open", "waiting", json!("customer"), Value::Null);
    assert_eq!(desk.history().await, [to_waiting]);

    desk.waits_until("2026-12-14").await;
    desk.replies(json!("waiting")).await;
    assert_eq!(desk.stands().await, of_customer());
    let agreed = || (AGREED, json!("2026-12-14"));
    let customer = || ("customer", Value::Null);
    let changes = [reason(agreed(), customer()), reason(customer(), agreed())];
    assert_eq!(desk.history().await[..2], changes);

    for then in ["open", "resolved"] {
        desk.waits_until("2026-12-14").await;
        desk.replies(json!(then)).await;
        assert_eq!(desk.stands().await, (json!(then), Value::Null, Value::Null));
    }
}

/// What a waiting ticket waits for can be changed, the reason or the date alone, which its history
/// says with who did it. The ticket waits since when it did, no add-on is told, as its state is the
/// same, and what it waits for given again is no change.
#[sqlx::test]
async fn what_a_waiting_ticket_waits_for_can_be_changed(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.waits_for("third_party").await;
    let since = desk.ticket().await["turn_since"].clone();
    let told = testing::state_changes(&desk.db).await;
    assert_eq!(told.len(), 1);

    desk.clock.advance(HOUR);
    desk.waits_until("2026-12-14").await;
    assert_eq!(desk.stands().await, waits(AGREED, json!("2026-12-14")));
    desk.waits_until("2026-12-14").await;
    desk.waits_until("2026-12-15").await;
    assert_eq!(desk.stands().await, waits(AGREED, json!("2026-12-15")));
    desk.waits_for("customer").await;
    desk.waits_for("customer").await;
    assert_eq!(desk.stands().await, waits("customer", Value::Null));

    let agreed = |day: &str| (AGREED, json!(day));
    let expected = [
        reason(agreed("2026-12-15"), ("customer", Value::Null)),
        reason(agreed("2026-12-14"), agreed("2026-12-15")),
        reason(("third_party", Value::Null), agreed("2026-12-14")),
        state("open", "waiting", json!("third_party"), Value::Null),
    ];
    assert_eq!(desk.history().await, expected);
    let uri = format!("/api/tickets/{}/history", desk.number);
    let last = &desk.admin.get(&uri).await[0];
    assert_eq!(last["made_by"]["agent"]["name"], "marco");
    assert_eq!(desk.ticket().await["turn_since"], since);
    assert_eq!(testing::state_changes(&desk.db).await, told);

    desk.admin.moves(desk.number, "closed").await;
    let answer = desk.asks(waiting("customer", Value::Null), REFUSED).await;
    assert_eq!(
        answer["error"],
        "The ticket is closed; a closed ticket cannot change."
    );
}

/// A change of what a ticket waits for, asked for only if it still waits, does not put back in
/// Waiting a ticket that its requester's message reopened meanwhile, nor one resolved or closed: it
/// is refused with the same sentence and code, and changes nothing. On a ticket that waits it is made
/// as any other.
#[sqlx::test]
async fn a_reopened_ticket_is_not_put_back_in_waiting_by_a_change_of_reason(db: PgPool) {
    let desk = Desk::new(db).await;
    let ada = Client::requester(&desk.db, ADA).await;
    let ada = ada.in_state(desk.admin.state.clone());
    let if_waiting = |reason: &str, day: Value| {
        let mut change = waiting(reason, day);
        change["only_if_waiting"] = json!(true);
        change
    };
    desk.waits_for("third_party").await;
    desk.asks(if_waiting(AGREED, json!("2026-12-14")), DONE)
        .await;
    assert_eq!(desk.stands().await, waits(AGREED, json!("2026-12-14")));

    for left in ["open", "resolved", "closed"] {
        if left == "open" {
            ada.writes_in_the_portal(desk.number).await;
        } else {
            // Said without that, it puts the ticket in Waiting, as ever.
            desk.waits_for("customer").await;
            assert_eq!(desk.stands().await, waits("customer", Value::Null));
            desk.admin.moves_as_before(desk.number, left).await;
        }
        let told = testing::state_changes(&desk.db).await;
        let (before, history) = (desk.ticket().await, desk.history().await);
        assert_eq!(before["state"], left);
        for change in [
            if_waiting(AGREED, json!("2026-12-15")),
            if_waiting("customer", Value::Null),
        ] {
            let answer = desk.asks(change, REFUSED).await;
            assert_eq!(
                answer["error"],
                "The ticket is no longer waiting, so it was left as it is."
            );
            assert_eq!(answer["code"], "ticket_not_waiting");
        }
        assert_eq!(desk.ticket().await, before);
        assert_eq!(desk.history().await, history);
        assert_eq!(testing::state_changes(&desk.db).await, told);
    }
}

/// A ticket is put in Waiting, and what it waits for changed, by an agent who works tickets, within
/// their customer access: outside it the ticket is not found, whatever is asked.
#[sqlx::test]
async fn the_reason_is_for_agents_who_work_the_ticket(db: PgPool) {
    let desk = Desk::new(db).await;
    let db = &desk.db;
    desk.waits_until("2026-12-14").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let brightfield = desk.ticket().await["customer"]["id"].clone();
    let brightfield = serde_json::from_value(brightfield).unwrap();
    let uri = format!("/api/tickets/{}/state", desk.number);
    let to_supplier = || waiting("third_party", Value::Null);
    let without_reason = || json!({"state": "waiting"});

    let elsewhere = CustomerAccess::Only(vec![oakmont]);
    let limited = agent_with(
        db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &elsewhere,
    )
    .await;
    let missing = StatusCode::NOT_FOUND;
    limited.does("PUT", &uri, to_supplier(), missing).await;
    limited.does("PUT", &uri, without_reason(), missing).await;
    let reader = agent_with(db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let forbidden = StatusCode::FORBIDDEN;
    reader.does("PUT", &uri, to_supplier(), forbidden).await;
    reader.does("PUT", &uri, without_reason(), forbidden).await;
    assert_eq!(desk.stands().await, waits(AGREED, json!("2026-12-14")));

    let theirs = CustomerAccess::Only(vec![brightfield]);
    let hers = agent_with(
        db,
        "sara@northgate.test",
        &[Permission::WorkTickets],
        &theirs,
    )
    .await;
    hers.does("PUT", &uri, to_supplier(), DONE).await;
    assert_eq!(desk.stands().await, waits("third_party", Value::Null));
}

/// In the portal a requester reads what their ticket waits for and the date of an agreed
/// intervention, in the list and on the ticket, and nothing of it once the ticket left Waiting.
/// Nothing else comes with it: not the ticket's SLA or its deadlines, nor who works on it, nor a
/// note. So a key requester reads a colleague's ticket, and to any other requester it answers as one
/// that does not exist.
#[sqlx::test]
async fn the_portal_says_what_a_ticket_waits_for(db: PgPool) {
    let desk = Desk::with_sla(db, Some(super::slas::office_hours())).await;
    let deadlines = desk.ticket().await["deadlines"].clone();
    assert!(
        !deadlines.as_array().unwrap().is_empty(),
        "none to withhold"
    );
    let (db, number) = (&desk.db, desk.number);
    let brightfield = desk.ticket().await["customer"]["id"].clone();
    let brightfield = serde_json::from_value(brightfield).unwrap();
    let kim = testing::requester(db, brightfield, "kim@brightfield.test").await;
    testing::requester(db, brightfield, "lea@brightfield.test").await;
    let key = format!("/api/requesters/{kim}/key");
    desk.admin.does("PUT", &key, json!({}), DONE).await;
    let uri = format!("/api/tickets/{number}/notes");
    let note = json!({"body": "The supplier is late again."});
    let written = StatusCode::CREATED;
    desk.admin.does("POST", &uri, note, written).await;

    let one = format!("/api/portal/tickets/{number}");
    let list = "/api/portal/tickets";
    let ada = Client::requester(db, ADA).await;
    let kim = Client::requester(db, "kim@brightfield.test").await;
    for (change, day) in [
        (waiting("customer", Value::Null), Value::Null),
        (waiting("third_party", Value::Null), Value::Null),
        (waiting(AGREED, json!("2026-12-14")), json!("2026-12-14")),
        (json!({"state": "open"}), Value::Null),
    ] {
        desk.asks(change.clone(), DONE).await;
        for (who, whose) in [
            (&ada, json!({"kind": "you"})),
            (
                &kim,
                json!({"kind": "colleague", "name": "ada@brightfield.test"}),
            ),
        ] {
            let ticket = who.get(&one).await;
            let expected = json!({
                "number": number, "title": "Printer jams", "state": change["state"],
                "waiting_reason": change["waiting_reason"], "agreed_date": day, "topic": null,
                "created_at": ticket["created_at"], "updated_at": ticket["updated_at"],
                "conversation": [{
                    "id": ticket["conversation"][0]["id"], "direction": "inbound",
                    "author": "Ada Fenwright", "yours": whose["kind"] == "you",
                    "automatic": false, "body": "Written by e-mail.\r\n",
                    "created_at": ticket["conversation"][0]["created_at"],
                }],
            });
            assert_eq!(ticket, expected);
            let row = json!({
                "number": number, "title": "Printer jams", "state": change["state"],
                "waiting_reason": change["waiting_reason"], "agreed_date": day, "topic": null,
                "requester": whose, "updated_at": ticket["updated_at"],
            });
            assert_eq!(who.get(list).await["tickets"], json!([row]));
        }
    }

    desk.waits_until("2026-12-14").await;
    let lea = Client::requester(db, "lea@brightfield.test").await;
    assert_eq!(lea.get(list).await["tickets"], json!([]));
    let none = format!("/api/portal/tickets/{}", number + 1000);
    let missing = StatusCode::NOT_FOUND;
    let not_hers = lea.does("GET", &one, Value::Null, missing).await;
    let no_ticket = lea.does("GET", &none, Value::Null, missing).await;
    assert_eq!(not_hers, no_ticket);
}

/// Add-ons are told what a ticket waits for with the change that puts it in Waiting, and with no
/// other; they do not read it on the ticket. An add-on resolves its ticket whatever it waits for.
#[sqlx::test]
async fn add_ons_are_told_the_reason_with_the_change(db: PgPool) {
    let desk = Desk::new(db).await;
    let db = &desk.db;
    desk.waits_until("2026-12-14").await;
    let watchtower = addon(
        db,
        &desk.admin,
        "watchtower",
        &[TICKETS_READ, TICKETS_WRITE],
    )
    .await;
    let number = desk.number;
    let uri = format!("/api/addon/tickets/{number}");
    let read = watchtower.get(&uri).await.to_string();
    assert!(read.contains("waiting"), "{read}");
    for withheld in ["waiting_reason", "agreed", "2026-12-14"] {
        assert!(!read.contains(withheld), "{withheld}: {read}");
    }

    desk.replies(json!("open")).await;
    desk.waits_for("third_party").await;
    let told: Vec<_> = testing::state_changes(db)
        .await
        .iter()
        .map(|change| {
            let of = |field: &str| change.get(field).cloned();
            let new = change["new_state"].as_str().unwrap().to_owned();
            (new, of("waiting_reason"), of("agreed_date"))
        })
        .collect();
    let agreed = (Some(json!(AGREED)), Some(json!("2026-12-14")));
    assert_eq!(
        told,
        [
            ("waiting".to_owned(), agreed.0, agreed.1),
            ("open".to_owned(), None, None),
            ("waiting".to_owned(), Some(json!("third_party")), None),
        ]
    );

    let customer = desk.ticket().await["customer"]["id"].clone();
    let body = json!({"customer_id": customer, "title": "Disk full"});
    let its = opened(&watchtower, "/api/addon/tickets", body).await;
    let uri = format!("/api/tickets/{its}/state");
    let agreed = waiting(AGREED, json!("2026-12-14"));
    desk.admin.does("PUT", &uri, agreed, DONE).await;
    let resolve = format!("/api/addon/tickets/{its}/resolve");
    watchtower.does("POST", &resolve, json!({}), DONE).await;
    let ticket = desk.admin.get(&format!("/api/tickets/{its}")).await;
    assert_eq!(ticket["state"], "resolved");
    assert_eq!(ticket["waiting_reason"], Value::Null);
    assert_eq!(ticket["agreed_date"], Value::Null);
}

/// The API description gives the reason and the date on the ticket as agents and requesters read it
/// and on its row of their lists, and in the event of a change of state, and on nothing else add-ons
/// or requesters read; it lists the reasons and the codes of the refusals.
#[test]
fn the_specification_describes_the_waiting_reason() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let schemas = spec["components"]["schemas"].as_object().unwrap();
    let reasons = json!(["customer", "third_party", "agreed_intervention"]);
    assert_eq!(schemas["WaitingReason"]["enum"], reasons);
    let codes = schemas["ProblemCode"].to_string();
    for code in [
        "waiting_reason_missing",
        "agreed_date_missing",
        "agreed_date_past",
        "ticket_not_waiting",
    ] {
        assert!(codes.contains(code), "{code}: {codes}");
    }
    for schema in [
        &schemas["AgentTicket"]["allOf"][1],
        &schemas["TicketSummary"],
        &schemas["TicketStateChanged"],
        &schemas["PortalTicket"],
        &schemas["PortalTicketDetail"],
    ] {
        assert!(schema["properties"]["waiting_reason"].is_object());
        assert_eq!(schema["properties"]["agreed_date"]["format"], "date");
    }
    let withheld = |name: &str| {
        (name.starts_with("Portal") && !["PortalTicket", "PortalTicketDetail"].contains(&name))
            || name.starts_with("Addon")
            || name == "TicketDetail"
    };
    for (name, schema) in schemas.iter().filter(|(name, _)| withheld(name)) {
        let schema = schema.to_string();
        for field in ["waiting_reason", "agreed_date"] {
            assert!(!schema.contains(field), "{field} of {name}");
        }
    }
}

/// The database holds the rule also when the code is bypassed: a waiting ticket has a reason, no
/// other ticket has one, and only an agreed intervention has a date.
#[sqlx::test]
async fn the_database_keeps_a_reason_on_every_waiting_ticket(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::let_tickets_change_past_the_core(&desk.db).await;
    for (change, constraint) in [
        ("state = 'waiting'", "tickets_wait_for_a_reason"),
        ("waiting_reason = 'customer'", "tickets_wait_for_a_reason"),
        (
            "state = 'waiting', waiting_reason = 'the weather'",
            "tickets_waiting_reason_is_known",
        ),
        (
            "state = 'waiting', waiting_reason = 'agreed_intervention'",
            "tickets_agreed_intervention_has_its_date",
        ),
        (
            "state = 'waiting', waiting_reason = 'customer', agreed_date = '2026-12-14'",
            "tickets_agreed_intervention_has_its_date",
        ),
        (
            "agreed_date = '2026-12-14'",
            "tickets_agreed_intervention_has_its_date",
        ),
    ] {
        let statement = format!("UPDATE tickets SET {change}");
        let result = sqlx::raw_sql(sqlx::AssertSqlSafe(statement))
            .execute(&desk.db)
            .await;
        let error = result.expect_err(change);
        let error = error.as_database_error().unwrap();
        assert_eq!(error.constraint(), Some(constraint), "{change}");
    }
}

/// The upgrade gives every waiting ticket the reason waiting for the customer and nothing else: the
/// others have none, and when each last changed, since when it waits, its order in the list and its
/// history, which says no reason for what it recorded before, stay as they were. The history goes on
/// from there.
#[sqlx::test(migrations = false)]
async fn after_the_upgrade_waiting_tickets_wait_for_the_customer(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "waiting reason")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let lena = testing::agent(&db, "lena@northgate.test").await;
    // As the core of before put a ticket in `state`: a row of its history, then the ticket.
    let mut tickets = Vec::new();
    for state in ["waiting", "open", "waiting", "resolved", "closed"] {
        let message = format!("<{}@brightfield.test>", tickets.len());
        let number = testing::ticket(&db, brightfield, None, &message).await;
        if state != "open" {
            sqlx::query(
                "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state, agent_id)
                 SELECT id, now(), state, $2, $3 FROM tickets WHERE number = $1",
            )
            .bind(number)
            .bind(state)
            .bind(lena)
            .execute(&db)
            .await
            .unwrap();
            sqlx::query("UPDATE tickets SET state = $2, turn_since = now() WHERE number = $1")
                .bind(number)
                .bind(state)
                .execute(&db)
                .await
                .unwrap();
        }
        tickets.push((number, state));
    }
    let instants = "SELECT number, updated_at, turn_since FROM tickets ORDER BY number";
    type Instants = Vec<(i64, time::OffsetDateTime, time::OffsetDateTime)>;
    let before: Instants = sqlx::query_as(instants).fetch_all(&db).await.unwrap();

    migrator.run(&db).await.unwrap();
    let after: Instants = sqlx::query_as(instants).fetch_all(&db).await.unwrap();
    assert_eq!(after, before);
    let admin = Client::new(&db).await;
    for &(number, state) in &tickets {
        let ticket = admin.get(&format!("/api/tickets/{number}")).await;
        let reason = (state == "waiting").then_some("customer");
        assert_eq!(ticket["state"], state);
        assert_eq!(ticket["waiting_reason"], json!(reason), "{state}");
        assert_eq!(ticket["agreed_date"], Value::Null);
    }

    let number = tickets[0].0;
    let uri = format!("/api/tickets/{number}/state");
    let supplier = waiting("third_party", Value::Null);
    admin.does("PUT", &uri, supplier, DONE).await;
    admin.moves(number, "open").await;
    let read = admin.get(&format!("/api/tickets/{number}/history")).await;
    let changes = read.as_array().unwrap().iter().map(|c| c["change"].clone());
    assert_eq!(
        changes.collect::<Vec<_>>(),
        [
            state("waiting", "open", Value::Null, Value::Null),
            reason(("customer", Value::Null), ("third_party", Value::Null)),
            state("open", "waiting", Value::Null, Value::Null),
        ]
    );
}
