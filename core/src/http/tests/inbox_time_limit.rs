//! The inbox time limit (docs/domain-rules.md, "SLAs"): who reads and sets it, by when each
//! message waiting in the inbox should be sorted and where it stands as time goes by, and when and
//! how a message left the inbox, which each way of sorting it records.
//!
//! The instants expected are worked out by hand from the calendar. The test clock starts on Monday
//! 2 March 2026 at 10:00 in Rome, 09:00 in UTC.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::portal_messages::e_mail_by;
use super::slas::{answer, conflict, make, office_hours};
use super::ticket_deadlines::forget_the_time_zone;
use super::ticket_origin::opened;
use super::ticket_turns::at;
use super::{ADA, Client, addon, agent_with, before_the_upgrade};
use crate::addons::PROPOSALS_WRITE;
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::roles::Permission;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const LIMIT: &str = "/api/inbox-time-limit";

/// A core on the test clock, with an Administrator signed in to it.
struct Desk {
    db: PgPool,
    state: AppState,
    admin: Client,
}

impl Desk {
    async fn new(db: &PgPool) -> Desk {
        let state = AppState {
            clock: Clock::test(),
            ..AppState::for_tests(db)
        };
        Desk {
            admin: Client::new(db).await.in_state(state.clone()),
            state,
            db: db.clone(),
        }
    }

    /// The clock moves on to `instant`.
    fn at(&self, instant: &str) {
        let instant = OffsetDateTime::parse(instant, &Rfc3339).unwrap();
        let on = instant - self.state.clock.now();
        self.state.clock.advance(on.try_into().unwrap());
    }

    /// Whether a limit can be counted, as every agent is told with the limit.
    async fn can_be_counted(&self) -> bool {
        self.admin.get(LIMIT).await["can_be_counted"] == true
    }

    async fn limit(&self, amount: i32, unit: &str) {
        let limit = json!({"limit": {"amount": amount, "unit": unit}});
        self.admin.does("PUT", LIMIT, limit, DONE).await;
    }

    /// An e-mail from `sender`, whom nobody knows or who departed, arrives and waits in the inbox;
    /// its id.
    async fn receives(&self, sender: &str) -> Uuid {
        waits_in_the_inbox(&self.state.clock, &self.db, sender).await
    }

    /// Where message `id` stands, in the inbox as when it is read alone.
    async fn stands(&self, id: Uuid) -> Value {
        let inbox = self.admin.get("/api/inbox").await;
        let mut messages = inbox.as_array().unwrap().iter();
        let listed = messages.find(|m| m["id"] == json!(id)).unwrap()["time_limit"].clone();
        let alone = self.admin.get(&format!("/api/inbox/{id}")).await;
        assert_eq!(alone["time_limit"], listed);
        listed
    }

    async fn threshold(&self, percent: i16) {
        let settings = json!({"country": "IT", "time_zone": "Europe/Rome",
                              "deadlines_to_respect_percent": 90, "at_risk_below_percent": percent});
        self.admin
            .does("PUT", "/api/sla-settings", settings, DONE)
            .await;
    }
}

/// An e-mail from `sender`, whom nobody knows or who departed, arrives and waits in the inbox; its id.
pub(super) async fn waits_in_the_inbox(clock: &Clock, db: &PgPool, sender: &str) -> Uuid {
    waits_answering(clock, db, sender, None).await
}

/// As [`waits_in_the_inbox`], answering the message with the id `answers`, if any.
pub(super) async fn waits_answering(
    clock: &Clock,
    db: &PgPool,
    sender: &str,
    answers: Option<&str>,
) -> Uuid {
    let answers = answers.map_or(String::new(), |id| format!("In-Reply-To: <{id}>\r\n"));
    let raw = format!(
        "From: {sender}\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <{}@mail.test>\r\n\
         {answers}Subject: Printer jams\r\n\r\nIt jams.\r\n",
        Uuid::new_v4()
    );
    let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let mut tx = db.begin().await.unwrap();
    let routed = crate::mail::route(&mut tx, clock, &incoming).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(routed, crate::mail::Routed::Inbox, "{sender}");
    sqlx::query_scalar("SELECT id FROM messages WHERE rfc_message_id = $1")
        .bind(&incoming.rfc_message_id)
        .fetch_one(db)
        .await
        .unwrap()
}

/// The inbox time limit as `agent` reads it, as it is written to set it.
async fn read(agent: &Client) -> Value {
    json!({"limit": agent.get(LIMIT).await["limit"]})
}

/// How a message that should be sorted by `due_at` stands, with this many seconds left.
fn standing(due_at: &str, state: &str, seconds_left: i64) -> Value {
    json!({"due_at": due_at, "state": state, "seconds_left": seconds_left})
}

/// A message is sorted by the end of the limit from its arrival, by the clock while no SLA exists,
/// through the night: in time until less than a quarter of the limit is left, then near, and past
/// it once its instant has gone by.
#[sqlx::test]
async fn without_an_sla_the_limit_counts_by_the_clock(db: PgPool) {
    let desk = Desk::new(&db).await;
    desk.limit(2, "hours").await;
    desk.at("2026-03-02T22:30:00Z");
    let message = desk.receives("guest@elsewhere.test").await;
    let due = "2026-03-03T00:30:00Z";
    for (instant, state, left) in [
        ("2026-03-02T22:30:00Z", "in_time", 7200),
        ("2026-03-03T00:00:00Z", "in_time", 1800),
        ("2026-03-03T00:00:01Z", "near", 1799),
        ("2026-03-03T00:30:00Z", "near", 0),
        ("2026-03-03T00:30:01Z", "past", -1),
        ("2026-03-04T00:30:00Z", "past", -86_400),
    ] {
        desk.at(instant);
        assert_eq!(
            desk.stands(message).await,
            standing(due, state, left),
            "{instant}"
        );
    }
}

/// Once an SLA exists the limit counts in the coverage of the default one, closed days aside: a
/// message that arrives at night has the whole limit from the opening, and one on a Friday
/// afternoon goes on on Monday. What is left, and by how much it is past, is time of the coverage.
#[sqlx::test]
async fn the_limit_counts_in_the_coverage_of_the_default_sla(db: PgPool) {
    let desk = Desk::new(&db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    desk.limit(60, "minutes").await;

    // Tuesday at 23:00 in Rome: until Wednesday at 09:30.
    desk.at("2026-03-03T22:00:00Z");
    let at_night = desk.receives("night@elsewhere.test").await;
    let due = "2026-03-04T08:30:00Z";
    for (instant, state, left) in [
        ("2026-03-04T07:30:00Z", "in_time", 3600),
        ("2026-03-04T08:15:01Z", "near", 899),
        ("2026-03-04T08:45:00Z", "past", -900),
    ] {
        desk.at(instant);
        assert_eq!(
            desk.stands(at_night).await,
            standing(due, state, left),
            "{instant}"
        );
    }

    // Friday at 17:30 in Rome: half an hour then, and the other on Monday until 09:00.
    desk.at("2026-03-06T16:30:00Z");
    let on_friday = desk.receives("friday@elsewhere.test").await;
    let due = "2026-03-09T08:00:00Z";
    for (instant, state, left) in [
        ("2026-03-08T12:00:00Z", "in_time", 1800),
        ("2026-03-09T07:45:00Z", "in_time", 900),
        ("2026-03-09T17:30:00Z", "past", -32_400),
        ("2026-03-10T05:00:00Z", "past", -32_400),
    ] {
        desk.at(instant);
        assert_eq!(
            desk.stands(on_friday).await,
            standing(due, state, left),
            "{instant}"
        );
    }
}

/// The limit, the default SLA and the standard threshold are read as they are now: changing one
/// changes where the messages already waiting stand, and without a limit they carry nothing.
#[sqlx::test]
async fn a_waiting_message_stands_by_what_holds_now(db: PgPool) {
    let desk = Desk::new(&db).await;
    let message = desk.receives("guest@elsewhere.test").await;
    assert_eq!(desk.stands(message).await, Value::Null);

    // From Monday at 10:00 in Rome.
    desk.limit(10, "hours").await;
    let by_the_clock = standing("2026-03-02T19:00:00Z", "in_time", 36_000);
    assert_eq!(desk.stands(message).await, by_the_clock);
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    // Eight hours on Monday and two on Tuesday.
    let in_office_hours = standing("2026-03-03T09:30:00Z", "in_time", 36_000);
    assert_eq!(desk.stands(message).await, in_office_hours);

    let mut mornings = office_hours();
    for day in mornings["coverage"].as_array_mut().unwrap() {
        day["closes"] = json!("13:30");
    }
    let mornings = make(&desk.admin, "Mornings", mornings).await;
    assert_eq!(desk.stands(message).await, in_office_hours);
    let uri = format!("/api/slas/{mornings}/default");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    // Three hours and a half on Monday, five on Tuesday and one and a half on Wednesday.
    let in_the_mornings = standing("2026-03-04T09:00:00Z", "in_time", 36_000);
    assert_eq!(desk.stands(message).await, in_the_mornings);
    // Editing the SLA that is no longer the default changes nothing, editing the default does.
    let mut late_hours = office_hours();
    for day in late_hours["coverage"].as_array_mut().unwrap() {
        day["opens"] = json!("10:00");
        day["closes"] = json!("19:00");
    }
    // Nine hours on Monday and one on Tuesday.
    let in_late_hours = standing("2026-03-03T10:00:00Z", "in_time", 36_000);
    for (sla, stands) in [(standard, in_the_mornings), (mornings, in_late_hours)] {
        let uri = format!("/api/slas/{sla}/versions");
        let made = StatusCode::CREATED;
        desk.admin
            .does("POST", &uri, late_hours.clone(), made)
            .await;
        assert_eq!(desk.stands(message).await, stands);
    }

    desk.at("2026-03-02T13:00:00Z");
    assert_eq!(desk.stands(message).await["state"], "in_time");
    desk.threshold(80).await;
    assert_eq!(desk.stands(message).await["state"], "near");

    let none = json!({"limit": null});
    desk.admin.does("PUT", LIMIT, none, DONE).await;
    assert_eq!(desk.stands(message).await, Value::Null);
}

/// The hours of the coverage are read by the installation's time zone as it is now: once it is
/// another, a message already waiting is due by that one's clock.
#[sqlx::test]
async fn another_time_zone_moves_when_a_waiting_message_is_due(db: PgPool) {
    let desk = Desk::new(&db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    desk.limit(1, "hours").await;
    desk.at("2026-03-03T22:00:00Z");
    let message = desk.receives("guest@elsewhere.test").await;
    let in_rome = standing("2026-03-04T08:30:00Z", "in_time", 3600);
    assert_eq!(desk.stands(message).await, in_rome);
    let settings = json!({"country": "IT", "time_zone": "Europe/London",
                          "deadlines_to_respect_percent": 90, "at_risk_below_percent": 25});
    desk.admin
        .does("PUT", "/api/sla-settings", settings, DONE)
        .await;
    let in_london = standing("2026-03-04T09:30:00Z", "in_time", 3600);
    assert_eq!(desk.stands(message).await, in_london);
}

/// A new help desk, and one that has just been upgraded, has no limit. Every agent reads it, one
/// limited to some customers too; setting it needs the permission to manage SLAs, and access to
/// all customers.
#[sqlx::test]
async fn who_manages_slas_sets_the_limit_and_every_agent_reads_it(db: PgPool) {
    let desk = Desk::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let only = CustomerAccess::Only(vec![brightfield]);
    let all = CustomerAccess::All;
    let manages = [Permission::ManageSlas];
    let others = [Permission::SortInbox, Permission::ViewMail];
    let mara = agent_with(&db, "mara@northgate.test", &manages, &all).await;
    let rita = agent_with(&db, "rita@northgate.test", &others, &all).await;
    let lena = agent_with(&db, "lena@northgate.test", &manages, &only).await;
    for agent in [&mara, &rita, &lena] {
        assert_eq!(read(agent).await, json!({"limit": null}));
    }

    let limit = json!({"limit": {"amount": 90, "unit": "minutes"}});
    mara.does("PUT", LIMIT, limit.clone(), DONE).await;
    for agent in [&rita, &lena] {
        let other = json!({"limit": {"amount": 1, "unit": "hours"}});
        agent.does("PUT", LIMIT, other, StatusCode::FORBIDDEN).await;
        let none = json!({"limit": null});
        agent.does("PUT", LIMIT, none, StatusCode::FORBIDDEN).await;
        assert_eq!(read(agent).await, limit);
    }
    // The standard values are set apart from it, and leave it as it is.
    desk.threshold(30).await;
    assert_eq!(read(&mara).await, limit);
}

/// A limit is at least 1 and at most 720 hours, in minutes or hours, and one the core can count: a
/// refusal leaves the one there was.
#[sqlx::test]
async fn a_limit_that_cannot_be_counted_is_refused(db: PgPool) {
    let desk = Desk::new(&db).await;
    desk.limit(1, "hours").await;
    let refused = async |amount: i32, unit: &str| {
        let limit = json!({"limit": {"amount": amount, "unit": unit}});
        let refused = answer(&desk.admin, "PUT", LIMIT, Some(limit)).await;
        let kept = json!({"limit": {"amount": 1, "unit": "hours"}});
        assert_eq!(read(&desk.admin).await, kept);
        refused
    };
    let at_least = "The inbox time limit must be at least 1: give null in its place for \
                    no limit.";
    assert_eq!(refused(0, "minutes").await, conflict(at_least));
    assert_eq!(refused(-3, "hours").await, conflict(at_least));
    let days = "The inbox time limit is in minutes or in hours, not in working days.";
    assert_eq!(refused(1, "working_days").await, conflict(days));
    let at_most = "The inbox time limit is at most 720 hours, which is 43,200 minutes.";
    for (amount, unit) in [(721, "hours"), (43_201, "minutes"), (i32::MAX, "hours")] {
        assert_eq!(refused(amount, unit).await, conflict(at_most));
    }
    for (amount, unit) in [(720, "hours"), (43_200, "minutes"), (1, "hours")] {
        desk.limit(amount, unit).await;
    }

    let no_hours = json!({"coverage": [], "national_holidays_closed": false});
    make(&desk.admin, "No hours", no_hours).await;
    let no_hours = "The inbox time limit cannot be counted in the hours of the default SLA: the \
                    coverage has no hours on any day.";
    assert_eq!(refused(30, "minutes").await, conflict(no_hours));
    let none = json!({"limit": null});
    desk.admin.does("PUT", LIMIT, none, DONE).await;
}

/// A limit set before the default SLA had no hours, or before the core stopped knowing the help
/// desk's time zone, is not counted: the inbox is read all the same, its messages without it.
#[sqlx::test]
async fn the_inbox_is_read_when_the_limit_cannot_be_counted(db: PgPool) {
    let desk = Desk::new(&db).await;
    desk.limit(1, "hours").await;
    let message = desk.receives("guest@elsewhere.test").await;
    let no_hours = json!({"coverage": [], "national_holidays_closed": false});
    assert!(desk.can_be_counted().await);
    make(&desk.admin, "No hours", no_hours).await;
    assert_eq!(desk.stands(message).await, Value::Null);
    assert!(!desk.can_be_counted().await);

    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let uri = format!("/api/slas/{standard}/default");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(desk.stands(message).await["state"], "in_time");
    assert!(desk.can_be_counted().await);
    forget_the_time_zone(&db).await;
    assert_eq!(desk.stands(message).await, Value::Null);
    assert!(!desk.can_be_counted().await);
}

/// An agent limited to some customers has the limit on the messages the inbox shows them, and is
/// told nothing of the others.
#[sqlx::test]
async fn a_limited_agent_has_the_limit_on_the_messages_they_see(db: PgPool) {
    let desk = Desk::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    for (customer, address) in [(brightfield, ADA), (oakmont, "otto@oakmont.test")] {
        let requester = testing::requester(&db, customer, address).await;
        crate::requesters::depart(&db, requester).await.unwrap();
    }
    desk.limit(1, "hours").await;
    let otto_s = desk.receives("otto@oakmont.test").await;
    desk.at("2026-03-02T09:30:00Z");
    desk.receives(ADA).await;
    desk.at("2026-03-02T10:15:01Z");

    let only = CustomerAccess::Only(vec![brightfield]);
    let lena = agent_with(&db, "lena@northgate.test", &[Permission::SortInbox], &only)
        .await
        .in_state(desk.state.clone());
    let inbox = lena.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1, "{inbox}");
    assert_eq!(inbox[0]["from_address"], ADA);
    let near = standing("2026-03-02T10:30:00Z", "near", 899);
    assert_eq!(inbox[0]["time_limit"], near);
    let uri = format!("/api/inbox/{otto_s}");
    lena.does("GET", &uri, json!({}), StatusCode::NOT_FOUND)
        .await;
    assert_eq!(desk.stands(otto_s).await["state"], "past");
}

/// How many messages the bar and the bench tell `agent` of: those waiting, near the limit, and past it.
pub(super) async fn count(agent: &Client) -> [u64; 3] {
    let count = agent.get("/api/inbox/count").await;
    ["waiting", "near", "past"].map(|field| count[field].as_u64().unwrap())
}

/// The same three numbers, told from the messages the inbox lists to `agent`.
pub(super) async fn listed(agent: &Client) -> [u64; 3] {
    let inbox = agent.get("/api/inbox").await;
    let inbox = inbox.as_array().unwrap();
    let standing = |state: &str| {
        let of = |m: &&Value| m["time_limit"]["state"] == state;
        inbox.iter().filter(of).count() as u64
    };
    [inbox.len() as u64, standing("near"), standing("past")]
}

/// The count says how many of the messages the agent's inbox lists are near the limit and how many
/// past it, as time goes by: an agent limited to some customers is told nothing of the others.
#[sqlx::test]
async fn the_count_of_the_inbox_says_how_many_are_near_or_past_the_limit(db: PgPool) {
    let desk = Desk::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    for (customer, address) in [(brightfield, ADA), (oakmont, "otto@oakmont.test")] {
        let requester = testing::requester(&db, customer, address).await;
        crate::requesters::depart(&db, requester).await.unwrap();
    }
    let limited = async |address: &str, customers: Vec<Uuid>| {
        let only = CustomerAccess::Only(customers);
        agent_with(&db, address, &[Permission::SortInbox], &only)
            .await
            .in_state(desk.state.clone())
    };
    let lena = limited("lena@northgate.test", vec![brightfield]).await;
    let nadia = limited("nadia@northgate.test", vec![]).await;
    assert_eq!(count(&desk.admin).await, [0, 0, 0]);

    desk.limit(1, "hours").await;
    desk.receives("otto@oakmont.test").await;
    desk.receives("guest@elsewhere.test").await;
    desk.at("2026-03-02T09:30:00Z");
    let ada_s = desk.receives(ADA).await;
    // Otto's and the guest's are due at 10:00 UTC, Ada's at 10:30.
    for (instant, everyone_s, lena_s) in [
        ("2026-03-02T09:30:00Z", [3, 0, 0], [1, 0, 0]),
        ("2026-03-02T09:45:01Z", [3, 2, 0], [1, 0, 0]),
        ("2026-03-02T10:15:01Z", [3, 1, 2], [1, 1, 0]),
        ("2026-03-02T10:30:01Z", [3, 0, 3], [1, 0, 1]),
    ] {
        desk.at(instant);
        for (agent, expected) in [
            (&desk.admin, everyone_s),
            (&lena, lena_s),
            (&nadia, [0, 0, 0]),
        ] {
            assert_eq!(count(agent).await, expected, "{instant}");
            assert_eq!(listed(agent).await, expected, "{instant}");
        }
    }

    // A message that leaves the inbox is counted no more.
    let uri = format!("/api/inbox/{ada_s}/discard");
    lena.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(count(&lena).await, [0, 0, 0]);
    assert_eq!(count(&desk.admin).await, [2, 0, 2]);
}

/// With no limit, and while the one there is cannot be counted, the count says how many messages
/// wait and none of them near or past it.
#[sqlx::test]
async fn without_a_limit_that_counts_the_count_is_of_the_waiting_alone(db: PgPool) {
    let desk = Desk::new(&db).await;
    desk.receives("guest@elsewhere.test").await;
    desk.at("2026-03-03T09:00:00Z");
    assert_eq!(count(&desk.admin).await, [1, 0, 0]);
    desk.limit(1, "hours").await;
    assert_eq!(count(&desk.admin).await, [1, 0, 1]);

    let no_hours = json!({"coverage": [], "national_holidays_closed": false});
    make(&desk.admin, "No hours", no_hours).await;
    assert_eq!(count(&desk.admin).await, [1, 0, 0]);
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let uri = format!("/api/slas/{standard}/default");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(count(&desk.admin).await, [1, 0, 1]);
    forget_the_time_zone(&db).await;
    assert_eq!(count(&desk.admin).await, [1, 0, 0]);
}

/// The inbox lists the 200 oldest messages, and the count is of those: the ones the limit is
/// nearest for.
#[sqlx::test]
async fn the_count_stops_where_the_list_does(db: PgPool) {
    let desk = Desk::new(&db).await;
    desk.limit(1, "hours").await;
    // The one that arrived last is written first: a count of any other 200 would have it, in time.
    desk.at("2026-03-02T09:30:00Z");
    desk.receives("last@elsewhere.test").await;
    let before = Clock::test();
    for n in 0..200 {
        waits_in_the_inbox(&before, &db, &format!("guest{n}@elsewhere.test")).await;
    }
    desk.at("2026-03-02T10:00:01Z");
    assert_eq!(count(&desk.admin).await, [200, 0, 200]);
    assert_eq!(listed(&desk.admin).await, [200, 0, 200]);
}

/// When and how message `id` was sorted, by the core's clock. Nothing reads it through the API
/// yet, so it is read where it is kept.
async fn sorted(db: &PgPool, id: Uuid) -> Option<(String, String)> {
    let (at, how): (Option<OffsetDateTime>, Option<String>) =
        sqlx::query_as("SELECT sorted_at, sorted_as FROM messages WHERE id = $1")
            .bind(id)
            .fetch_one(db)
            .await
            .unwrap();
    at.map(|at| (at.format(&Rfc3339).unwrap(), how.unwrap()))
}

/// Opening a ticket from a message, attaching it to one and discarding it, by hand or by accepting
/// what an add-on proposes, each record when it was done and which of the three it was. A message
/// that waits, one whose sorting was refused and one that came to its ticket by itself have nothing.
#[sqlx::test]
async fn every_way_out_of_the_inbox_records_when_and_how(db: PgPool) {
    let desk = Desk::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let assistant = addon(&db, &desk.admin, "assistant", &[PROPOSALS_WRITE])
        .await
        .in_state(desk.state.clone());
    let body = json!({"customer_id": brightfield, "title": "VPN down"});
    let ticket = opened(&desk.admin, "/api/tickets", body).await;
    let mut expected = Vec::new();

    for (minute, how, path, body, status, proposal) in [
        (
            11,
            "opened",
            "ticket",
            json!({"customer_id": brightfield}),
            StatusCode::CREATED,
            json!({"action": "open_ticket", "customer_id": brightfield}),
        ),
        (
            12,
            "attached",
            "attach",
            json!({"ticket_number": ticket}),
            DONE,
            json!({"action": "attach", "ticket_number": ticket}),
        ),
        (
            13,
            "discarded",
            "discard",
            json!({}),
            DONE,
            json!({"action": "discard"}),
        ),
    ] {
        // Each from someone else: whoever a ticket was opened for is known from then on.
        let by_hand = desk
            .receives(&format!("guest{minute}@elsewhere.test"))
            .await;
        let accepted = desk
            .receives(&format!("visitor{minute}@elsewhere.test"))
            .await;
        desk.at(&format!("2026-03-02T09:{minute}:00Z"));
        let uri = format!("/api/inbox/{by_hand}/{path}");
        desk.admin.does("POST", &uri, body, status).await;

        let mut content = proposal;
        content["kind"] = json!("triage");
        let proposal =
            json!({"message_id": accepted, "content": content, "rationale": "It looks so."});
        let made = StatusCode::CREATED;
        assistant
            .does("POST", "/api/addon/proposals", proposal, made)
            .await;
        let message = desk.admin.get(&format!("/api/inbox/{accepted}")).await;
        let id = message["proposal"]["id"].as_str().unwrap();
        desk.at(&format!("2026-03-02T09:{minute}:30Z"));
        let uri = format!("/api/proposals/{id}/accept");
        desk.admin
            .does("POST", &uri, json!({}), StatusCode::OK)
            .await;

        for (message, second) in [(by_hand, "00"), (accepted, "30")] {
            let at = format!("2026-03-02T09:{minute}:{second}Z");
            expected.push((message, at, how));
        }
    }
    // Sorting again is refused, and changes nothing of the first time.
    desk.at("2026-03-02T10:00:00Z");
    let uri = format!("/api/inbox/{}/discard", expected[0].0);
    desk.admin
        .does("POST", &uri, json!({}), StatusCode::CONFLICT)
        .await;
    for (message, at, how) in expected {
        assert_eq!(sorted(&db, message).await, Some((at, how.to_owned())));
    }

    let waits = desk.receives("someone@elsewhere.test").await;
    let uri = format!("/api/inbox/{waits}/attach");
    let nowhere = json!({"ticket_number": 9999});
    desk.admin
        .does("POST", &uri, nowhere, StatusCode::NOT_FOUND)
        .await;
    assert_eq!(sorted(&db, waits).await, None);

    // From whom a ticket was opened for: it opens one of its own.
    let number = e_mail_by(
        &desk.state.clock,
        &db,
        "guest11@elsewhere.test",
        "Guest",
        "Scanner offline",
        None,
    )
    .await;
    let joined: Uuid = sqlx::query_scalar(
        "SELECT m.id FROM messages m JOIN tickets t ON t.id = m.ticket_id WHERE t.number = $1",
    )
    .bind(number)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(sorted(&db, joined).await, None);
}

/// The database lets no message out of the inbox, whatever writes to it, without when and how it
/// was sorted.
#[sqlx::test]
async fn the_database_lets_no_message_leave_the_inbox_unsorted(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::ticket(&db, brightfield, None, "<first@brightfield.test>").await;
    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    for change in [
        "ticket_id = (SELECT id FROM tickets)",
        "discarded_at = now()",
        "discarded_at = now(), sorted_at = now(), sorted_as = 'opened'",
    ] {
        let refused = sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE messages SET {change} WHERE id = $1"
        )))
        .bind(message)
        .execute(&db)
        .await
        .unwrap_err();
        let code = refused.as_database_error().unwrap().code();
        assert_eq!(code.as_deref(), Some("23514"), "{change}: {refused}");
    }
}

/// The upgrade says when and how a message was sorted where the database knows both: one discarded,
/// and one a ticket was opened from, or that was attached to one, by accepting a proposal. Sorted by
/// hand stays unknown, also when the ticket has the message's subject for title, as one opened by
/// hand with that title has; it says nothing of one that came to its ticket by itself or still waits,
/// and sets no limit.
#[sqlx::test(migrations = false)]
async fn the_upgrade_says_how_messages_were_sorted_where_it_is_known(db: PgPool) {
    let migrator = before_the_upgrade(&db, "inbox time limit").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let agent = testing::agent(&db, "omar@northgate.test").await;
    // Each ticket is opened at 8.
    let ticket = async |title: &str, origin: &str| -> i64 {
        sqlx::query_scalar(
            "INSERT INTO tickets (id, customer_id, title, state, origin, created_at, updated_at)
             VALUES (gen_random_uuid(), $1, $2, 'open', $3, $4::timestamptz, $4::timestamptz)
             RETURNING number",
        )
        .bind(brightfield)
        .bind(title)
        .bind(origin)
        .bind(at(8))
        .fetch_one(&db)
        .await
        .unwrap()
    };
    let received = async |number: Option<i64>, subject: &str, hour: u8| -> Uuid {
        sqlx::query_scalar(
            "INSERT INTO messages (id, ticket_id, direction, from_address, subject, created_at)
             VALUES (gen_random_uuid(), (SELECT id FROM tickets WHERE number = $1), 'inbound', $2,
                     $3, $4::timestamptz)
             RETURNING id",
        )
        .bind(number)
        .bind(ADA)
        .bind(subject)
        .bind(at(hour))
        .fetch_one(&db)
        .await
        .unwrap()
    };
    let mut expected = Vec::new();

    expected.push((received(None, "Still waiting", 7).await, None));
    let discarded = received(None, "Toner on sale", 7).await;
    sqlx::query("UPDATE messages SET discarded_at = $2::timestamptz WHERE id = $1")
        .bind(discarded)
        .bind(at(9))
        .execute(&db)
        .await
        .unwrap();
    expected.push((discarded, Some((at(9), "discarded"))));

    let routed = ticket("Printer jams", "mail").await;
    expected.push((received(Some(routed), "Printer jams", 8).await, None));
    let from_the_inbox = ticket("Mouse broken", "mail").await;
    let by_hand = received(Some(from_the_inbox), "Mouse broken", 7).await;
    expected.push((by_hand, None));
    // The upgrade that brought the origin took it for one from mail, though an agent opened it by
    // hand and attached the message later.
    let same_title = ticket("Called about the badge", "mail").await;
    let attached_later = received(Some(same_title), "Called about the badge", 7).await;
    expected.push((attached_later, None));

    crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &[], &[])
        .await
        .unwrap();
    let accepted = async |message: Uuid, content: Value| {
        sqlx::query(
            "INSERT INTO proposals (id, addon_id, message_id, kind, content, rationale, state,
                                    decided_by, decided_at)
             SELECT gen_random_uuid(), id, $1, 'triage', $2, '{}', 'accepted', $3, $4::timestamptz
             FROM addons",
        )
        .bind(message)
        .bind(content)
        .bind(agent)
        .bind(at(10))
        .execute(&db)
        .await
        .unwrap();
    };
    let proposed = ticket("Lift stuck", "mail").await;
    let opened_it = received(Some(proposed), "Lift stuck", 7).await;
    let content = json!({"kind": "triage", "action": "open_ticket", "customer_id": brightfield});
    accepted(opened_it, content).await;
    expected.push((opened_it, Some((at(8), "opened"))));
    let called = ticket("Called about the VPN", "agent").await;
    let attached = received(Some(called), "VPN again", 9).await;
    let content = json!({"kind": "triage", "action": "attach", "ticket_number": called});
    accepted(attached, content).await;
    expected.push((attached, Some((at(10), "attached"))));

    migrator.run(&db).await.unwrap();
    for (message, how) in expected {
        let how = how.map(|(at, how)| (at, how.to_owned()));
        assert_eq!(sorted(&db, message).await, how, "{message}");
    }
    let admin = Client::new(&db).await;
    assert_eq!(read(&admin).await, json!({"limit": null}));
    let inbox = admin.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1, "{inbox}");
    assert_eq!(inbox[0]["time_limit"], Value::Null);
}
