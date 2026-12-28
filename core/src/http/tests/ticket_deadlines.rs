//! A ticket's SLA and its deadlines (docs/domain-rules.md, "SLAs"; ADR 0019): the version of its
//! customer's SLA the ticket takes as it is opened, by each way of opening one; when its first
//! response and its solution are due, where each stands as time goes by, how it ends, which of the
//! two is nearest, and how both start again as the ticket's priority or its customer changes. Read
//! on the ticket and on its row of the ticket list, as agents read them.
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
use super::slas::{make, office_hours};
use super::ticket_origin::{opened, proposed, waiting};
use super::{ADA, Client, addon, agent_with, crossed};
use crate::addons::{PROPOSALS_WRITE, TICKETS_READ, TICKETS_WRITE};
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;

/// When a ticket opened as the test clock starts is due under `office_hours`, whose three working
/// days are 28 hours and a half: 8 on Monday, 9:30 on Tuesday and on Wednesday, and 1:30 on
/// Thursday, until 10:00 in Rome.
const DUE: &str = "2026-03-05T09:00:00Z";
/// Just after it.
const LATE: &str = "2026-03-05T09:00:01Z";
/// When the first response to a ticket from mail or the portal opened as the test clock starts is
/// due under `office_hours`: four hours on, at 14:00 in Rome.
const REPLY_DUE: &str = "2026-03-02T13:00:00Z";
/// Just after it.
const REPLY_LATE: &str = "2026-03-02T13:00:01Z";

/// A core on the test clock, with an Administrator signed in to it.
pub(super) struct Desk {
    pub(super) db: PgPool,
    pub(super) state: AppState,
    pub(super) admin: Client,
    pub(super) brightfield: Uuid,
}

impl Desk {
    pub(super) async fn new(db: PgPool) -> Desk {
        let state = AppState {
            clock: Clock::test(),
            ..AppState::for_tests(&db)
        };
        Desk {
            admin: Client::new(&db).await.in_state(state.clone()),
            brightfield: testing::customer(&db, "Brightfield").await,
            state,
            db,
        }
    }

    /// The clock moves on to `instant`.
    pub(super) fn at(&self, instant: &str) {
        let instant = OffsetDateTime::parse(instant, &Rfc3339).unwrap();
        let on = instant - self.state.clock.now();
        self.state.clock.advance(on.try_into().unwrap());
    }

    /// The number of a ticket the Administrator opens by hand for `customer`.
    pub(super) async fn opens(&self, customer: Uuid) -> i64 {
        let body = json!({"customer_id": customer, "title": "VPN down"});
        opened(&self.admin, "/api/tickets", body).await
    }

    /// The number of the ticket an e-mail of Ada's opens.
    pub(super) async fn ada_writes(&self) -> i64 {
        let clock = &self.state.clock;
        e_mail_by(clock, &self.db, ADA, "Ada Fenwright", "Printer jams", None).await
    }

    pub(super) async fn puts(&self, uri: &str, body: Value) {
        self.admin.does("PUT", uri, body, DONE).await;
    }

    /// Gives Brightfield another SLA.
    pub(super) async fn chooses(&self, choice: Value) {
        let uri = format!("/api/customers/{}/sla", self.brightfield);
        self.puts(&uri, choice).await;
    }

    pub(super) async fn threshold(&self, percent: i16) {
        let settings = json!({"country": "IT", "time_zone": "Europe/Rome",
                              "deadlines_to_respect_percent": 90, "at_risk_below_percent": percent});
        self.puts("/api/sla-settings", settings).await;
    }

    pub(super) async fn stands(&self, number: i64) -> String {
        stands(&self.admin, number).await
    }

    /// Which deadline of ticket `number` is the nearest, on the ticket as on its row.
    async fn nearest(&self, number: i64) -> Option<String> {
        self.stands(number).await;
        let ticket = self.admin.get(&format!("/api/tickets/{number}")).await;
        let deadlines = ticket["deadlines"].as_array().unwrap();
        let mut nearest = deadlines.iter().filter(|d| d["nearest"] == true);
        let kind = nearest
            .next()
            .map(|d| d["kind"].as_str().unwrap().to_owned());
        assert!(nearest.next().is_none(), "one at most: {ticket}");
        kind
    }

    /// The Administrator replies on ticket `number`, which goes to the state `then`.
    pub(super) async fn replies(&self, number: i64, then: &str) {
        let uri = format!("/api/tickets/{number}/replies");
        let closes = then == "closed";
        let reply = json!({"body": "Restart it.", "then": if closes { "open" } else { then }});
        self.admin
            .does("POST", &uri, reply, StatusCode::ACCEPTED)
            .await;
        if closes {
            self.admin.moves_as_before(number, then).await;
        }
    }

    /// The Administrator gives ticket `number` the priority `priority`.
    pub(super) async fn gives(&self, number: i64, priority: &str) {
        let uri = format!("/api/tickets/{number}/priority");
        self.puts(&uri, json!({"priority": priority})).await;
    }

    /// The Administrator moves ticket `number` to `customer`, its requester moving along (`move`) or
    /// staying (`remove`).
    pub(super) async fn moves_to(&self, number: i64, customer: Uuid, requester: &str) {
        let uri = format!("/api/tickets/{number}/customer");
        let to = json!({"customer_id": customer, "requester": requester});
        self.admin.does("PUT", &uri, to, StatusCode::OK).await;
    }

    /// The Administrator edits the SLA `sla`, which says `content` from then on.
    pub(super) async fn edits(&self, sla: &str, content: Value) {
        let uri = format!("/api/slas/{sla}/versions");
        self.admin
            .does("POST", &uri, content, StatusCode::CREATED)
            .await;
    }

    /// A customer with an SLA by name of its own, whose times are `times` at all hours for a normal
    /// ticket, and none for another.
    async fn customer_with(&self, name: &str, sla: &str, times: Value) -> Uuid {
        let customer = testing::customer(&self.db, name).await;
        let mut content = office_hours();
        content["times"] = json!({"normal": times});
        content["times"]["normal"]["at_all_hours"] = json!(true);
        let id = make(&self.admin, sla, content).await;
        let choice = json!({"choice": "named", "sla_id": id});
        self.puts(&format!("/api/customers/{customer}/sla"), choice)
            .await;
        customer
    }

    /// The Administrator puts ticket `number` in Waiting for `reason`, on a date when it is agreed.
    pub(super) async fn waits_for(&self, number: i64, reason: &str, date: Option<&str>) {
        let body = json!({"state": "waiting", "waiting_reason": reason, "agreed_date": date});
        self.puts(&format!("/api/tickets/{number}/state"), body)
            .await;
    }

    /// Checks that the solution of each of `tickets`, opened by hand under the SLA `Standard`,
    /// stands as `solution` says.
    async fn all_stand(&self, tickets: &[i64], solution: &str) {
        for &number in tickets {
            assert_eq!(
                self.stands(number).await,
                format!("Standard 1: solution {solution}"),
                "ticket {number}"
            );
        }
    }
}

/// The SLA and the deadlines of ticket `number` as `agent` reads them, in a few words:
/// `Standard 1: solution by 2026-03-05T09:00:00Z running`, without the instant for one that has no
/// due instant; its row of the list says the same.
async fn stands(agent: &Client, number: i64) -> String {
    let ticket = agent.get(&format!("/api/tickets/{number}")).await;
    let list = agent.get("/api/tickets").await;
    let mut rows = list.as_array().unwrap().iter();
    let row = rows.find(|row| row["number"] == number).unwrap();
    for field in ["sla", "deadlines"] {
        assert_eq!(row[field], ticket[field], "the row of ticket {number}");
    }
    let sla = match &ticket["sla"] {
        Value::Null => "no SLA".to_owned(),
        sla => format!("{} {}", sla["name"].as_str().unwrap(), sla["version"]),
    };
    let deadlines = ticket["deadlines"].as_array().unwrap().iter().map(|d| {
        let word = |field: &str| d[field].as_str().unwrap();
        let (kind, state) = (word("kind"), word("state"));
        let Some(due) = d["due_at"].as_str() else {
            return format!("{kind} {state}");
        };
        assert_ne!(state, "stopped", "with a due instant: {d}");
        format!("{kind} by {due} {state}")
    });
    match deadlines.collect::<Vec<_>>().join(", ").as_str() {
        "" => sla,
        deadlines => format!("{sla}: {deadlines}"),
    }
}

/// A content with one time, the solution time of normal tickets, in office hours or at all hours.
fn solution_in(amount: i32, unit: &str, at_all_hours: bool) -> Value {
    let mut content = office_hours();
    let solution = json!({"amount": amount, "unit": unit});
    content["times"] = json!({"normal": {"solution": solution, "at_all_hours": at_all_hours}});
    content
}

/// Leaves the installation with a time zone the core does not know, as one with another time-zone
/// database can.
pub(super) async fn forget_the_time_zone(db: &PgPool) {
    sqlx::query("UPDATE installation_settings SET time_zone = 'Europe/Atlantis'")
        .execute(db)
        .await
        .unwrap();
}

/// A ticket from mail, from the portal or opened by an agent, by hand or from the inbox, takes its
/// customer's SLA with a solution deadline counted from its opening, and so does one that follows
/// a closed ticket, whatever that one had. One from mail, which one opened from the inbox is, or
/// from the portal has a first response deadline too, and one opened by hand has not. One an add-on
/// opens takes no SLA.
#[sqlx::test]
async fn every_way_of_opening_a_ticket_but_an_add_on_s_takes_the_customer_s_sla(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let (admin, brightfield) = (&desk.admin, desk.brightfield);
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(desk.state.clone());
    let assistant = addon(&db, admin, "assistant", &[PROPOSALS_WRITE])
        .await
        .in_state(desk.state.clone());
    // Opened and closed before any SLA was made.
    let closed = desk.ada_writes().await;
    let first: String = sqlx::query_scalar("SELECT rfc_message_id FROM messages")
        .fetch_one(&db)
        .await
        .unwrap();
    admin.moves(closed, "closed").await;
    make(admin, "Standard", office_hours()).await;

    let by_hand = desk.opens(brightfield).await;
    let for_ada = json!({"customer_id": brightfield, "title": "VPN down", "requester_email": ADA});
    let for_ada = opened(admin, "/api/tickets", for_ada).await;
    for number in [by_hand, for_ada] {
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: solution by {DUE} running"),
            "by hand"
        );
    }
    let mut tickets = vec![("by e-mail", desk.ada_writes().await)];
    let clock = &desk.state.clock;
    let follows = Some(format!("<{first}>"));
    let subject = "Re: Printer jams";
    let by_mail = e_mail_by(clock, &db, ADA, "Ada", subject, follows.as_deref()).await;
    tickets.push(("by e-mail, following a closed one", by_mail));

    let names = json!({"names": {"en": "Hardware", "it": "Hardware"}});
    let topic = admin
        .does("POST", "/api/topics", names, StatusCode::CREATED)
        .await;
    let body =
        json!({"title": "Scanner offline", "message": "Since noon.", "topic_id": topic["id"]});
    let in_the_portal = opened(&ada, "/api/portal/tickets", body).await;
    tickets.push(("in the portal", in_the_portal));
    let uri = format!("/api/portal/tickets/{closed}/messages");
    let again = opened(&ada, &uri, json!({"body": "It jams again."})).await;
    tickets.push(("in the portal, following a closed one", again));

    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let uri = format!("/api/inbox/{message}/ticket");
    let sorted = opened(admin, &uri, json!({"customer_id": brightfield})).await;
    tickets.push(("from the inbox", sorted));
    let headers = format!("From: {ADA}\r\nAuto-Submitted: auto-replied\r\nSubject: Out of office");
    let message = waiting(&db, admin, &headers).await;
    let accepted = proposed(admin, &assistant, message, brightfield).await;
    tickets.push(("by accepting a proposal", accepted));

    for (how, number) in tickets {
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: first_response by {REPLY_DUE} running, solution by {DUE} running"),
            "{how}"
        );
    }

    let watchtower = addon(&db, admin, "watchtower", &[TICKETS_WRITE])
        .await
        .in_state(desk.state.clone());
    let body = json!({"customer_id": brightfield, "title": "Disk full", "priority": "urgent"});
    let by_addon = opened(&watchtower, "/api/addon/tickets", body).await;
    assert_eq!(desk.stands(by_addon).await, "no SLA");
    let uri = format!("/api/addon/tickets/{by_addon}/resolve");
    watchtower.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(desk.stands(by_addon).await, "no SLA");
    assert_eq!(desk.stands(closed).await, "no SLA", "opened before the SLA");
}

/// A ticket takes the SLA its customer has: the default, whichever it is then, one by name or
/// none. A child ticket has that of its own customer. A priority the SLA gives no solution time
/// has no deadline.
#[sqlx::test]
async fn a_ticket_takes_the_sla_its_customer_has(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let brightfield = desk.brightfield;
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, "no SLA");
    make(&desk.admin, "Standard", office_hours()).await;
    let day = make(&desk.admin, "One day", solution_in(24, "hours", true)).await;
    let mut only_first = office_hours();
    only_first["times"]["normal"]["solution"] = Value::Null;
    let no_time = make(&desk.admin, "First replies", only_first).await;

    let standard = format!("Standard 1: solution by {DUE} running");
    let one_day = "One day 1: solution by 2026-03-03T09:00:00Z running";
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, standard);
    desk.chooses(json!({"choice": "named", "sla_id": day}))
        .await;
    let child = desk.opens(brightfield).await;
    assert_eq!(desk.stands(child).await, one_day);
    let northgate = testing::help_desk(&db).await;
    let parent = desk.opens(northgate).await;
    testing::attach(&db, child, parent).await.unwrap();
    assert_eq!(desk.stands(child).await, one_day);
    assert_eq!(desk.stands(parent).await, standard);

    desk.chooses(json!({"choice": "named", "sla_id": no_time}))
        .await;
    assert_eq!(
        desk.stands(desk.opens(brightfield).await).await,
        "First replies 1"
    );
    desk.chooses(json!({"choice": "none"})).await;
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, "no SLA");
    desk.chooses(json!({"choice": "default"})).await;
    let uri = format!("/api/slas/{day}/default");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, one_day);
}

/// Editing an SLA, retiring it, making another one the default, giving the customer another one or
/// none, and changing the time zone, change nothing on the tickets already open. A customer that
/// still has a retired SLA by name keeps it, and its new tickets take it, in its latest version,
/// until another choice is made.
#[sqlx::test]
async fn what_happens_to_slas_changes_no_open_ticket(db: PgPool) {
    let desk = Desk::new(db).await;
    let brightfield = desk.brightfield;
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    desk.chooses(json!({"choice": "named", "sla_id": standard}))
        .await;
    let before = desk.opens(brightfield).await;

    let edit = solution_in(2, "hours", true);
    let uri = format!("/api/slas/{standard}/versions");
    let (status, answer) = desk.admin.call("POST", &uri, Some(edit)).await;
    assert!(status.is_success(), "{answer}");
    let edited = "Standard 2: solution by 2026-03-02T11:00:00Z running";
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, edited);

    let premium = make(&desk.admin, "Premium", solution_in(1, "hours", true)).await;
    let uri = format!("/api/slas/{premium}/default");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    let uri = format!("/api/slas/{standard}/retire");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    assert_eq!(
        desk.stands(desk.opens(brightfield).await).await,
        edited,
        "the customer still has the retired SLA by name"
    );

    desk.chooses(json!({"choice": "default"})).await;
    let premium = "Premium 1: solution by 2026-03-02T10:00:00Z running";
    assert_eq!(desk.stands(desk.opens(brightfield).await).await, premium);
    desk.chooses(json!({"choice": "none"})).await;
    let settings = json!({"country": "IT", "time_zone": "Asia/Tokyo",
                          "deadlines_to_respect_percent": 90, "at_risk_below_percent": 25});
    desk.puts("/api/sla-settings", settings).await;
    assert_eq!(
        desk.stands(before).await,
        format!("Standard 1: solution by {DUE} running")
    );
}

/// The solution time counts in the coverage of the version, over nights, weekends, national
/// holidays and the closed days it lists, or by the clock at all hours, and from the next opening
/// for a ticket opened outside the coverage.
#[sqlx::test]
async fn the_solution_time_counts_in_the_coverage(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut four_hours = solution_in(4, "hours", false);
    four_hours["closed_days"] = json!(["2026-04-07"]);
    make(&desk.admin, "Standard", four_hours).await;
    let always = make(&desk.admin, "Always", solution_in(4, "hours", true)).await;

    // Friday 3 April at 17:00 in Rome, on summer time. An hour is left of the day; Easter Monday
    // is closed, and so is the Tuesday the SLA lists: the other three end on Wednesday at 11:30.
    desk.at("2026-04-03T15:00:00Z");
    assert_eq!(
        desk.stands(desk.opens(desk.brightfield).await).await,
        "Standard 1: solution by 2026-04-08T09:30:00Z running"
    );
    let choice = json!({"choice": "named", "sla_id": always});
    desk.chooses(choice).await;
    assert_eq!(
        desk.stands(desk.opens(desk.brightfield).await).await,
        "Always 1: solution by 2026-04-03T19:00:00Z running"
    );
    desk.chooses(json!({"choice": "default"})).await;
    // Saturday the 11th at noon: from Monday at 08:30 to 12:30.
    desk.at("2026-04-11T10:00:00Z");
    assert_eq!(
        desk.stands(desk.opens(desk.brightfield).await).await,
        "Standard 1: solution by 2026-04-13T10:30:00Z running"
    );
}

/// As time goes by a deadline runs, is at risk once less working time is left than the threshold's
/// share of what it was given, and is missed once its due instant has passed, with nothing done to
/// the ticket. A quarter of 28 hours and a half are 7:07:30: from 12:22:30 on Wednesday, with 5:37:30
/// left of that day and 1:30 of Thursday.
#[sqlx::test]
async fn a_deadline_runs_then_is_at_risk_then_missed(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    for (instant, state) in [
        ("2026-03-04T11:22:30Z", "running"),
        ("2026-03-04T11:22:31Z", "at_risk"),
        (DUE, "at_risk"),
        (LATE, "missed"),
        ("2026-06-01T09:00:00Z", "missed"),
    ] {
        desk.at(instant);
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: solution by {DUE} {state}"),
            "at {instant}"
        );
    }
}

/// The time a deadline is given is that of the ticket's own priority: from Monday at 10:00 four hours
/// for an urgent ticket, and for a low one five working days, 47 hours and a half, which the 46 left
/// of the week do not hold: until Monday the 9th at 10:00.
#[sqlx::test]
async fn the_time_is_that_of_the_priority_the_ticket_is_opened_with(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    for (priority, due) in [
        ("urgent", "2026-03-02T13:00:00Z"),
        ("low", "2026-03-09T09:00:00Z"),
    ] {
        let body =
            json!({"customer_id": desk.brightfield, "title": "VPN down", "priority": priority});
        let number = opened(&desk.admin, "/api/tickets", body).await;
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: solution by {due} running"),
            "{priority}"
        );
    }
}

/// What is left of a deadline is counted in the coverage of the version the ticket took, whatever
/// the SLA says since: in one of Mondays only, nothing would be left on Wednesday.
#[sqlx::test]
async fn at_risk_goes_by_the_version_the_ticket_took(db: PgPool) {
    let desk = Desk::new(db).await;
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    let mut mondays = office_hours();
    mondays["coverage"].as_array_mut().unwrap().truncate(1);
    let uri = format!("/api/slas/{standard}/versions");
    desk.admin
        .does("POST", &uri, mondays, StatusCode::CREATED)
        .await;
    for (instant, state) in [
        ("2026-03-04T11:22:30Z", "running"),
        ("2026-03-04T11:22:31Z", "at_risk"),
    ] {
        desk.at(instant);
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: solution by {DUE} {state}"),
            "at {instant}"
        );
    }
}

/// A deadline that counts at all hours is at risk by the clock, also at night, and also under a time
/// zone the core does not know any more, as the clock needs none. Four hours from 22:00 in Rome end
/// at 02:00, and an hour is a quarter of them.
#[sqlx::test]
async fn a_deadline_at_all_hours_is_at_risk_by_the_clock(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Always", solution_in(4, "hours", true)).await;
    desk.at("2026-03-02T21:00:00Z");
    let number = desk.opens(desk.brightfield).await;
    let by_the_clock = |state: &str| format!("Always 1: solution by 2026-03-03T01:00:00Z {state}");
    assert_eq!(desk.stands(number).await, by_the_clock("running"));
    desk.at("2026-03-03T00:00:00Z");
    assert_eq!(desk.stands(number).await, by_the_clock("running"));
    desk.at("2026-03-03T00:00:01Z");
    assert_eq!(desk.stands(number).await, by_the_clock("at_risk"));
    forget_the_time_zone(&db).await;
    assert_eq!(desk.stands(number).await, by_the_clock("at_risk"));
}

/// The threshold is the customer's own or, without one, the installation's, each as it is when the
/// ticket is read. Under 0 no ticket is at risk, and under 100 every one is once any of its time
/// has passed.
#[sqlx::test]
async fn at_risk_goes_by_the_threshold_of_the_ticket_s_customer(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&desk.admin, "Standard", office_hours()).await;
    let ours = desk.opens(desk.brightfield).await;
    let theirs = desk.opens(oakmont).await;
    let state = async |number: i64| {
        let stands = desk.stands(number).await;
        stands.rsplit(' ').next().unwrap().to_owned()
    };
    let own = async |percent: Option<i16>| {
        let uri = format!("/api/customers/{}/sla-values", desk.brightfield);
        let values =
            json!({"deadlines_to_respect_percent": null, "at_risk_below_percent": percent});
        desk.puts(&uri, values).await;
    };

    desk.threshold(100).await;
    assert_eq!(state(ours).await, "running", "all of its time is left");
    // Tuesday at 10:00: 9 hours and a half are gone, a third, and two thirds are left.
    desk.at("2026-03-03T09:00:00Z");
    assert_eq!([state(ours).await, state(theirs).await], ["at_risk"; 2]);
    desk.threshold(25).await;
    assert_eq!([state(ours).await, state(theirs).await], ["running"; 2]);
    own(Some(67)).await;
    assert_eq!(state(ours).await, "at_risk");
    assert_eq!(state(theirs).await, "running");
    own(Some(66)).await;
    assert_eq!(state(ours).await, "running");

    desk.at(DUE);
    own(Some(0)).await;
    assert_eq!(state(ours).await, "running");
    assert_eq!(state(theirs).await, "at_risk");
    own(None).await;
    assert_eq!(state(ours).await, "at_risk");
}

/// Resolving a ticket ends its solution deadline, by hand, with a reply or with the other children
/// of its parent: met up to its due instant, missed after it. Once ended it stands so as time goes
/// by, closed as well.
#[sqlx::test]
async fn resolving_a_ticket_ends_its_solution_deadline(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let northgate = testing::help_desk(&db).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;

    let mut resolved = Vec::new();
    for (instant, state) in [(DUE, "met"), (LATE, "missed")] {
        // Each opened as the clock starts, before it moves on.
        let mut tickets = Vec::new();
        for _ in 0..4 {
            tickets.push(desk.ada_writes().await);
        }
        resolved.push((instant, state, tickets));
    }
    for (instant, state, tickets) in &resolved {
        desk.at(instant);
        let [by_hand, replied, child, other] = tickets[..] else {
            unreachable!()
        };
        desk.admin.moves(by_hand, "resolved").await;
        let uri = format!("/api/tickets/{replied}/replies");
        let reply = json!({"body": "Restart it.", "then": "resolved"});
        desk.admin
            .does("POST", &uri, reply, StatusCode::ACCEPTED)
            .await;
        let parent = desk.opens(northgate).await;
        for child in [child, other] {
            testing::attach(&db, child, parent).await.unwrap();
        }
        let uri = format!("/api/tickets/{parent}/resolve-children");
        let body = json!({"body": "It works again."});
        desk.admin.does("POST", &uri, body, StatusCode::OK).await;
        for number in tickets {
            assert_eq!(
                desk.stands(*number).await,
                format!(
                    "Standard 1: first_response by {REPLY_DUE} missed, solution by {DUE} {state}"
                )
            );
        }
    }
    desk.at("2026-06-01T09:00:00Z");
    for (_, state, tickets) in &resolved {
        desk.admin.moves(tickets[0], "closed").await;
        for number in tickets {
            assert_eq!(
                desk.stands(*number).await,
                format!(
                    "Standard 1: first_response by {REPLY_DUE} missed, solution by {DUE} {state}"
                )
            );
        }
    }
}

/// A missed deadline is never rewritten, whatever happens to the ticket: one that ended so, and one
/// past its due instant on a ticket not resolved yet.
#[sqlx::test]
async fn a_missed_deadline_stays_missed(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&desk.admin, "Standard", office_hours()).await;
    let resolved = desk.opens(desk.brightfield).await;
    let not_yet = desk.opens(desk.brightfield).await;
    desk.at(LATE);
    desk.admin.moves(resolved, "resolved").await;
    let missed = format!("by {DUE} missed");
    for number in [resolved, not_yet] {
        for (day, state) in ["open", "waiting", "open", "resolved", "waiting", "open"]
            .into_iter()
            .enumerate()
        {
            desk.admin.moves(number, state).await;
            desk.all_stand(&[number], &missed).await;
            if number == not_yet {
                desk.at(&format!("2026-03-{:02}T09:00:00Z", 9 + day));
            }
        }
        let uri = format!("/api/tickets/{number}/priority");
        desk.puts(&uri, json!({"priority": "urgent"})).await;
        let uri = format!("/api/tickets/{number}/customer");
        let to = json!({"customer_id": oakmont, "requester": "remove"});
        desk.admin.does("PUT", &uri, to, StatusCode::OK).await;
        desk.admin.moves_as_before(number, "closed").await;
    }
    desk.all_stand(&[resolved, not_yet], &missed).await;

    for change in [
        "UPDATE ticket_deadlines SET due_at = due_at + interval '1 day'",
        "UPDATE ticket_deadlines SET ended_at = NULL, outcome = NULL",
        "DELETE FROM ticket_deadlines",
        "TRUNCATE ticket_deadlines",
    ] {
        let refused = sqlx::query(change).execute(&db).await.unwrap_err();
        assert_eq!(
            refused.as_database_error().unwrap().code().as_deref(),
            Some("23001"),
            "{change}: {refused}"
        );
    }
}

/// A ticket closed without being resolved is judged as it was closed: a deadline missed by then
/// stays missed, and one that was not is neither met nor missed, ever.
#[sqlx::test]
async fn a_ticket_closed_without_being_resolved_is_judged_as_it_was_closed(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let in_time = desk.opens(desk.brightfield).await;
    let late = desk.opens(desk.brightfield).await;
    desk.at(DUE);
    desk.admin.moves_as_before(in_time, "closed").await;
    assert_eq!(desk.stands(in_time).await, "Standard 1");
    desk.at(LATE);
    desk.admin.moves_as_before(late, "closed").await;
    for instant in [LATE, "2026-06-01T09:00:00Z"] {
        desk.at(instant);
        assert_eq!(desk.stands(in_time).await, "Standard 1");
        assert_eq!(
            desk.stands(late).await,
            format!("Standard 1: solution by {DUE} missed")
        );
    }
}

/// When the due instant cannot be worked out, as with a time zone the core does not know any more,
/// an e-mail opens its ticket all the same, without its deadlines; the deadlines there are keep
/// their due instants, and are missed after them.
#[sqlx::test]
async fn a_ticket_whose_deadline_cannot_be_counted_is_opened_without_it(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let before = desk.ada_writes().await;
    forget_the_time_zone(&db).await;

    let logs = super::Logs::default();
    let number = {
        let _capturing = logs.capture();
        desk.ada_writes().await
    };
    let told = logs.text();
    assert!(told.contains("cannot be worked out"), "{told}");
    for deadline in ["FirstResponse", "Solution"] {
        let named = format!("ticket={number} deadline={deadline} ");
        assert!(told.contains(&named), "{told}");
    }
    assert_eq!(desk.stands(number).await, "Standard 1");
    desk.at(DUE);
    let running =
        format!("Standard 1: first_response by {REPLY_DUE} missed, solution by {DUE} running");
    assert_eq!(desk.stands(before).await, running);
    desk.at(LATE);
    desk.admin.moves(before, "resolved").await;
    desk.admin.moves(number, "resolved").await;
    let missed =
        format!("Standard 1: first_response by {REPLY_DUE} missed, solution by {DUE} missed");
    assert_eq!(desk.stands(before).await, missed);
    assert_eq!(desk.stands(number).await, "Standard 1");
}

/// Opening a ticket and giving its customer another SLA at the same moment take their turn on the
/// customer: the ticket has the SLA of before or the one after, with the deadline of that one.
#[sqlx::test]
async fn a_ticket_opened_as_its_customer_changes_sla_takes_one_of_the_two(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let ours = desk.brightfield;
    make(&desk.admin, "Standard", office_hours()).await;
    let day = make(&desk.admin, "One day", solution_in(24, "hours", true)).await;
    for opened_first in [true, false] {
        desk.chooses(json!({"choice": "default"})).await;
        let body = json!({"customer_id": ours, "title": "VPN down"});
        let choice = json!({"choice": "named", "sla_id": day});
        let uri = format!("/api/customers/{ours}/sla");
        let (ticket, chosen) = crossed(
            &db,
            ("SELECT 1 FROM customers WHERE id = $1 FOR UPDATE", ours),
            opened_first,
            desk.admin.call("POST", "/api/tickets", Some(body)),
            desk.admin.call("PUT", &uri, Some(choice)),
        )
        .await;
        assert_eq!(chosen.0, DONE, "{}", chosen.1);
        assert_eq!(ticket.0, StatusCode::CREATED, "{}", ticket.1);
        let expected = if opened_first {
            format!("Standard 1: solution by {DUE} running")
        } else {
            "One day 1: solution by 2026-03-03T09:00:00Z running".to_owned()
        };
        let number = ticket.1["number"].as_i64().unwrap();
        assert_eq!(desk.stands(number).await, expected);
    }
}

/// An e-mail opens its ticket without waiting for a change of the SLAs under way, here an edit that
/// holds their turn with the new version written, and takes the SLA as it read before.
#[sqlx::test]
async fn an_e_mail_waits_for_no_change_of_the_slas(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let mut change = db.begin().await.unwrap();
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(crate::advisory_locks::SLAS)
        .execute(&mut *change)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO sla_versions (id, sla_id, number, created_at, national_holidays_closed)
         SELECT gen_random_uuid(), id, 2, now(), false FROM slas",
    )
    .execute(&mut *change)
    .await
    .unwrap();
    let number = desk.ada_writes().await;
    change.commit().await.unwrap();
    let running =
        format!("Standard 1: first_response by {REPLY_DUE} running, solution by {DUE} running");
    assert_eq!(desk.stands(number).await, running);
    // Read once it is saved: from then on it is the one tickets take, and it gives no times.
    assert_eq!(desk.stands(desk.ada_writes().await).await, "Standard 2");
}

/// Agents read a ticket's SLA and deadlines within their customer access, with no permission.
/// Add-ons, in what they read and in the events they are told, and requesters in the portal are
/// given nothing of either.
#[sqlx::test]
async fn a_ticket_s_sla_and_deadlines_are_for_agents_only(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let (admin, brightfield) = (&desk.admin, desk.brightfield);
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, brightfield, ADA).await;
    make(admin, "Standard", office_hours()).await;
    let number = desk.ada_writes().await;
    let elsewhere = desk.opens(oakmont).await;

    let only = CustomerAccess::Only([brightfield].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &only)
        .await
        .in_state(desk.state.clone());
    let running =
        format!("Standard 1: first_response by {REPLY_DUE} running, solution by {DUE} running");
    assert_eq!(stands(&limited, number).await, running);
    let uri = format!("/api/tickets/{elsewhere}");
    let refused = limited
        .does("GET", &uri, json!({}), StatusCode::NOT_FOUND)
        .await;
    let list = limited.get("/api/tickets").await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");

    let reader = addon(&db, admin, "reader", &[TICKETS_READ])
        .await
        .in_state(desk.state.clone());
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(desk.state.clone());
    admin.moves(number, "resolved").await;
    let events: Vec<Value> = sqlx::query_scalar("SELECT data FROM events")
        .fetch_all(&db)
        .await
        .unwrap();
    assert!(!events.is_empty());
    for (who, read) in [
        ("a limited agent, elsewhere", refused),
        (
            "an add-on",
            reader.get(&format!("/api/addon/tickets/{number}")).await,
        ),
        ("an add-on's events", json!(events)),
        ("the portal's list", ada.get("/api/portal/tickets").await),
        (
            "the portal's ticket",
            ada.get(&format!("/api/portal/tickets/{number}")).await,
        ),
    ] {
        let read = read.to_string();
        for withheld in ["sla", "deadline", "Standard", DUE, REPLY_DUE] {
            assert!(!read.contains(withheld), "{who}, {withheld}: {read}");
        }
    }
}

/// The API description gives the SLA and the deadlines on the ticket as agents read it and on its
/// row of the list, and on nothing add-ons or requesters read.
#[test]
fn the_specification_describes_the_sla_and_the_deadlines_for_agents() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let schemas = spec["components"]["schemas"].as_object().unwrap();
    assert_eq!(
        schemas["TicketDeadlineState"]["enum"],
        json!(["running", "at_risk", "missed", "stopped", "met"])
    );
    assert_eq!(
        schemas["TicketDeadlineKind"]["enum"],
        json!(["first_response", "solution"])
    );
    let required = schemas["TicketDeadline"]["required"].as_array().unwrap();
    assert!(required.contains(&json!("nearest")), "{required:?}");
    assert!(!required.contains(&json!("due_at")), "{required:?}");
    let required = schemas["TicketSla"]["required"].as_array().unwrap();
    assert!(required.contains(&json!("times")), "{required:?}");
    for schema in [
        &schemas["AgentTicket"]["allOf"][1],
        &schemas["TicketSummary"],
    ] {
        assert!(schema["properties"]["sla"].is_object(), "{schema}");
        let required = schema["required"].as_array().unwrap();
        assert!(required.contains(&json!("deadlines")), "{schema}");
    }
    let withheld = |name: &str| {
        name.starts_with("Portal") || name.starts_with("Addon") || name == "TicketDetail"
    };
    for (name, schema) in schemas.iter().filter(|(name, _)| withheld(name)) {
        // A type that adds to another is written as all of the two.
        let parts = schema["allOf"].as_array().cloned().unwrap_or_default();
        for part in parts.iter().chain([schema]) {
            for field in ["sla", "deadlines"] {
                assert_eq!(part["properties"].get(field), None, "{field} of {name}");
            }
        }
    }
    let of_its_own = &schemas["AddonTicket"]["allOf"][1]["properties"];
    assert!(of_its_own["reference"].is_object(), "{of_its_own}");
}

/// The tickets open at the upgrade have no SLA and get none, though their customer had one before
/// it, as an installation that ran the core between two releases can have.
#[sqlx::test(migrations = false)]
async fn the_tickets_open_at_the_upgrade_have_no_sla(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "ticket deadlines")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<first@brightfield.test>").await;
    let admin = Client::new(&db).await;
    make(&admin, "Standard", office_hours()).await;
    migrator.run(&db).await.unwrap();

    assert_eq!(stands(&admin, number).await, "no SLA");
    admin.moves(number, "resolved").await;
    assert_eq!(stands(&admin, number).await, "no SLA");
}

/// The database holds that a ticket an add-on opened has no SLA, whatever writes to it.
#[sqlx::test]
async fn the_database_gives_no_sla_to_a_ticket_an_add_on_opened(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let watchtower = addon(&db, &desk.admin, "watchtower", &[TICKETS_WRITE]).await;
    let body = json!({"customer_id": desk.brightfield, "title": "Disk full"});
    opened(&watchtower, "/api/addon/tickets", body).await;
    let refused = sqlx::query("UPDATE tickets SET sla_version_id = (SELECT id FROM sla_versions)")
        .execute(&db)
        .await
        .unwrap_err();
    assert_eq!(
        refused.as_database_error().unwrap().constraint(),
        Some("tickets_from_an_addon_have_no_sla")
    );
}

/// Each time is its own: an SLA that gives a priority no first response time gives its tickets none
/// from mail either, and one that gives it no solution time leaves them the first response alone.
#[sqlx::test]
async fn a_priority_without_one_of_the_times_has_no_deadline_of_it(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "One day", solution_in(24, "hours", true)).await;
    let mut only_first = office_hours();
    only_first["times"]["normal"]["solution"] = Value::Null;
    let only_first = make(&desk.admin, "First replies", only_first).await;
    assert_eq!(
        desk.stands(desk.ada_writes().await).await,
        "One day 1: solution by 2026-03-03T09:00:00Z running"
    );
    desk.chooses(json!({"choice": "named", "sla_id": only_first}))
        .await;
    assert_eq!(
        desk.stands(desk.ada_writes().await).await,
        format!("First replies 1: first_response by {REPLY_DUE} running")
    );
}

/// The first response time counts in the coverage, from the next opening for a ticket that comes
/// outside it, and is at risk under the threshold of the ticket's customer as the solution's is.
#[sqlx::test]
async fn the_first_response_counts_in_the_coverage_and_is_at_risk_then_missed(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    // Monday at 20:00 in Rome: four hours from Tuesday at 08:30, of which one is a quarter.
    desk.at("2026-03-02T19:00:00Z");
    let number = desk.ada_writes().await;
    for (instant, state) in [
        ("2026-03-03T10:30:00Z", "running"),
        ("2026-03-03T10:30:01Z", "at_risk"),
        ("2026-03-03T11:30:00Z", "at_risk"),
        ("2026-03-03T11:30:01Z", "missed"),
    ] {
        desk.at(instant);
        let stands = desk.stands(number).await;
        let expected = format!("first_response by 2026-03-03T11:30:00Z {state},");
        assert!(stands.contains(&expected), "{instant}: {stands}");
    }
}

/// The first reply an agent writes ends the first response deadline, whatever state it leaves the
/// ticket in: met up to its due instant, missed after it. The replies that follow change nothing.
#[sqlx::test]
async fn the_first_reply_ends_the_first_response(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let states = ["open", "waiting", "resolved", "closed"];
    let mut tickets = Vec::new();
    for (instant, ended) in [(REPLY_DUE, "met"), (REPLY_LATE, "missed")] {
        for then in states {
            tickets.push((instant, ended, then, desk.ada_writes().await));
        }
    }
    let first = |ended: &str| format!("Standard 1: first_response by {REPLY_DUE} {ended}");
    for &(instant, ended, then, number) in &tickets {
        desk.at(instant);
        desk.replies(number, then).await;
        let stands = desk.stands(number).await;
        assert!(stands.starts_with(&first(ended)), "{then}: {stands}");
    }
    desk.at("2026-03-04T09:00:00Z");
    for (_, ended, then, number) in tickets {
        if then != "closed" {
            desk.replies(number, "waiting").await;
        }
        let stands = desk.stands(number).await;
        assert!(stands.starts_with(&first(ended)), "{then}: {stands}");
    }
}

/// The first response time runs on while the ticket waits or is resolved, as time goes by: it is due
/// when it was, at risk and then missed meanwhile, also on a ticket that waited and is open again.
#[sqlx::test]
async fn the_first_response_time_never_stops(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let mut tickets = Vec::new();
    for state in ["waiting", "resolved", "waiting"] {
        let number = desk.ada_writes().await;
        desk.admin.moves_as_before(number, state).await;
        tickets.push(number);
    }
    for (instant, state) in [
        ("2026-03-02T11:00:00Z", "running"),
        (REPLY_DUE, "at_risk"),
        (REPLY_LATE, "missed"),
    ] {
        desk.at(instant);
        if state == "running" {
            desk.admin.moves(tickets[2], "open").await;
        }
        for number in &tickets {
            let stands = desk.stands(*number).await;
            let expected = format!("Standard 1: first_response by {REPLY_DUE} {state},");
            assert!(stands.starts_with(&expected), "{instant}: {stands}");
        }
    }
}

/// Only a reply an agent writes on the ticket ends its first response deadline: not a note, an
/// agent's or an add-on's, not an announcement from the ticket or from its parent, not a message
/// received, an automatic one included, nor a draft reply an add-on proposed that nobody sent. Nor
/// does what is done to the ticket: a wait or a resolution. Another priority and another customer,
/// which start its time again while no agent replied, find none in any of them.
#[sqlx::test]
async fn nothing_but_a_reply_ends_the_first_response(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let (admin, brightfield) = (&desk.admin, desk.brightfield);
    let ada = testing::requester(&db, brightfield, ADA).await;
    crate::key_requesters::mark(&db, ada, Some(ADA))
        .await
        .unwrap();
    make(admin, "Standard", office_hours()).await;
    let number = desk.ada_writes().await;
    let running =
        format!("Standard 1: first_response by {REPLY_DUE} running, solution by {DUE} running");
    let still = async |what: &str| assert_eq!(desk.stands(number).await, running, "{what}");

    let made = StatusCode::CREATED;
    let note = json!({"body": "The toner is new."});
    let uri = format!("/api/tickets/{number}/notes");
    let (status, answer) = admin.call("POST", &uri, Some(note.clone())).await;
    assert!(status.is_success(), "{answer}");
    let assistant = addon(&db, admin, "assistant", &[PROPOSALS_WRITE, TICKETS_WRITE])
        .await
        .in_state(desk.state.clone());
    let uri = format!("/api/addon/tickets/{number}/notes");
    let (status, answer) = assistant.call("POST", &uri, Some(note)).await;
    assert!(status.is_success(), "{answer}");
    still("a note").await;

    let draft = json!({"ticket_number": number, "rationale": "It helped before.",
                       "content": {"kind": "reply", "body": "Restart it."}});
    let proposal = assistant
        .does("POST", "/api/addon/proposals", draft, made)
        .await;
    let uri = format!("/api/proposals/{}/accept", proposal["id"].as_str().unwrap());
    let accepted = admin.does("POST", &uri, json!({}), StatusCode::OK).await;
    assert_eq!(accepted["reply_body"], "Restart it.");
    still("a draft reply not sent").await;

    // From mail too, so that the ticket the announcement is written on has the deadline as well.
    let northgate = testing::help_desk(&db).await;
    let sara = "sara@northgate.test";
    testing::requester(&db, northgate, sara).await;
    let clock = &desk.state.clock;
    let parent = e_mail_by(clock, &db, sara, "Sara", "Printers down", None).await;
    testing::attach(&db, number, parent).await.unwrap();
    let uri = format!("/api/tickets/{parent}/announcements");
    let body = json!({"body": "The print server is down."});
    admin.does("POST", &uri, body, made).await;
    let on_the_parent = admin.get(&format!("/api/tickets/{parent}")).await;
    assert!(
        on_the_parent
            .to_string()
            .contains("The print server is down."),
        "{on_the_parent}"
    );
    assert_eq!(desk.stands(parent).await, running, "an announcement");
    still("an announcement").await;

    let first: String =
        sqlx::query_scalar("SELECT rfc_message_id FROM messages WHERE from_address = $1")
            .bind(ADA)
            .fetch_one(&db)
            .await
            .unwrap();
    let first = format!("<{first}>");
    for subject in [
        "Re: Printer jams",
        "Out of office\r\nAuto-Submitted: auto-replied",
    ] {
        let clock = &desk.state.clock;
        let joined = e_mail_by(clock, &db, ADA, "Ada", subject, Some(&first)).await;
        assert_eq!(joined, number);
    }
    let in_the_portal = Client::requester(&db, ADA)
        .await
        .in_state(desk.state.clone());
    in_the_portal.writes_in_the_portal(number).await;
    still("a message received").await;

    // Nor is any of it a reply when the priority changes: the first response's time starts again.
    desk.at("2026-03-02T10:00:00Z");
    desk.gives(parent, "high").await;
    assert_eq!(
        desk.stands(parent).await,
        "Standard 1: first_response by 2026-03-02T11:00:00Z running, \
         solution by 2026-03-03T08:30:00Z running",
        "another priority after an announcement"
    );
    desk.gives(number, "high").await;
    admin.moves(number, "waiting").await;
    assert_eq!(
        desk.stands(number).await,
        "Standard 1: first_response by 2026-03-02T11:00:00Z running, solution stopped",
        "another priority and a wait"
    );
    admin.moves_as_before(number, "resolved").await;
    assert_eq!(
        desk.stands(number).await,
        "Standard 1: first_response by 2026-03-02T11:00:00Z running, solution met"
    );

    // Moved without its requester, it is replied to through the key requester it finds there.
    let oakmont = testing::customer(&db, "Oakmont").await;
    let otto = testing::requester(&db, oakmont, "otto@oakmont.test").await;
    crate::key_requesters::mark(&db, otto, Some("otto@oakmont.test"))
        .await
        .unwrap();
    desk.at("2026-03-02T10:30:00Z");
    desk.moves_to(number, oakmont, "remove").await;
    let first = "Standard 1: solution met, first_response by 2026-03-02T11:30:00Z";
    assert_eq!(
        desk.stands(number).await,
        format!("{first} running"),
        "a move"
    );
    desk.replies(number, "resolved").await;
    assert_eq!(desk.stands(number).await, format!("{first} met"));
}

/// The message an agent sends as they resolve the children of a parent is a reply on each child it
/// is written on, and on a child whose requester was written to on another too.
#[sqlx::test]
async fn resolving_the_children_replies_on_each(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let parent = desk.opens(testing::help_desk(&db).await).await;
    let (written_on, other) = (desk.ada_writes().await, desk.ada_writes().await);
    for child in [written_on, other] {
        testing::attach(&db, child, parent).await.unwrap();
    }
    let uri = format!("/api/tickets/{parent}/resolve-children");
    let body = json!({"body": "It works again."});
    desk.admin.does("POST", &uri, body, StatusCode::OK).await;
    for number in [written_on, other] {
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: first_response by {REPLY_DUE} met, solution by {DUE} met")
        );
    }
}

/// Closing a ticket nobody replied to ends its first response deadline as it was then: missed when
/// past its due instant, and neither met nor missed, ever, when not.
#[sqlx::test]
async fn a_ticket_closed_without_a_reply_is_judged_as_it_was_closed(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let in_time = desk.ada_writes().await;
    let late = desk.ada_writes().await;
    let resolved = desk.ada_writes().await;
    let resolved_late = desk.ada_writes().await;
    for number in [resolved, resolved_late] {
        desk.admin.moves_as_before(number, "resolved").await;
    }
    desk.at(REPLY_DUE);
    for number in [in_time, resolved] {
        desk.admin.moves_as_before(number, "closed").await;
    }
    desk.at(REPLY_LATE);
    for number in [late, resolved_late] {
        desk.admin.moves_as_before(number, "closed").await;
    }
    for instant in [REPLY_LATE, "2026-06-01T09:00:00Z"] {
        desk.at(instant);
        assert_eq!(desk.stands(in_time).await, "Standard 1");
        assert_eq!(
            desk.stands(resolved).await,
            format!("Standard 1: solution by {DUE} met")
        );
        assert_eq!(
            desk.stands(late).await,
            format!("Standard 1: first_response by {REPLY_DUE} missed")
        );
        assert_eq!(
            desk.stands(resolved_late).await,
            format!("Standard 1: first_response by {REPLY_DUE} missed, solution by {DUE} met"),
            "resolved in time, and never replied to"
        );
        assert_eq!(desk.nearest(late).await, None, "it has ended");
    }
}

/// Of two replies sent at the same moment only the first counts: one in time is not made late by
/// the other, which comes just after it.
#[sqlx::test]
async fn of_two_replies_at_once_the_first_counts(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.ada_writes().await;
    let uri = format!("/api/tickets/{number}");
    let id = desk.admin.get(&uri).await["id"].as_str().unwrap().parse();
    desk.at(REPLY_DUE);
    let uri = format!("{uri}/replies");
    let reply = |body: &str| Some(json!({"body": body}));
    let (one, other) = crossed(
        &db,
        (
            "SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE",
            id.unwrap(),
        ),
        true,
        desk.admin.call("POST", &uri, reply("Restart it.")),
        desk.admin.call("POST", &uri, reply("Or change the toner.")),
    )
    .await;
    for (status, answer) in [one, other] {
        assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    }
    assert_eq!(
        desk.stands(number).await,
        format!("Standard 1: first_response by {REPLY_DUE} met, solution stopped")
    );
}

/// The nearest deadline is, of those that have not ended, the one due first, also once it is
/// missed: the first response's when both are due together, and none when all have ended.
#[sqlx::test]
async fn the_nearest_deadline_is_the_one_due_first_of_those_not_ended(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    let (first, solution) = (
        Some("first_response".to_owned()),
        Some("solution".to_owned()),
    );
    assert_eq!(desk.nearest(desk.ada_writes().await).await, None, "no SLA");
    make(&desk.admin, "Standard", office_hours()).await;
    let mut equal = office_hours();
    equal["times"]["normal"]["solution"] = json!({"amount": 4, "unit": "hours"});
    let equal = make(&desk.admin, "Equal", equal).await;
    let mut sooner = office_hours();
    sooner["times"]["normal"]["solution"] = json!({"amount": 3, "unit": "hours"});
    let sooner = make(&desk.admin, "Sooner", sooner).await;

    assert_eq!(
        desk.nearest(desk.opens(desk.brightfield).await).await,
        solution
    );
    let replied = desk.ada_writes().await;
    let unanswered = desk.ada_writes().await;
    for (sla, nearest) in [(equal, &first), (sooner, &solution)] {
        desk.chooses(json!({"choice": "named", "sla_id": sla}))
            .await;
        assert_eq!(&desk.nearest(desk.ada_writes().await).await, nearest);
    }

    assert_eq!(desk.nearest(replied).await, first);
    desk.replies(replied, "open").await;
    assert_eq!(desk.nearest(replied).await, solution);
    desk.at(LATE);
    assert_eq!(
        desk.nearest(replied).await,
        solution,
        "missed, and not ended"
    );
    assert_eq!(desk.nearest(unanswered).await, first, "both missed");
    desk.admin.moves_as_before(unanswered, "resolved").await;
    assert_eq!(
        desk.nearest(unanswered).await,
        first,
        "a reply is still owed"
    );
    desk.replies(unanswered, "resolved").await;
    assert_eq!(desk.nearest(unanswered).await, None);
    desk.admin.moves(replied, "resolved").await;
    assert_eq!(desk.nearest(replied).await, None);
}

/// A ticket opened with its solution deadline before the upgrade that brings the first response's
/// gets none, as if its SLA had not said it, and keeps the one it has.
#[sqlx::test(migrations = false)]
async fn a_ticket_open_at_the_upgrade_gets_no_first_response_deadline(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "first response deadline")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let desk = Desk::new(db.clone()).await;
    let ada = testing::requester(&db, desk.brightfield, ADA).await;
    let number = testing::ticket(&db, desk.brightfield, Some(ada), "<first@mail.test>").await;
    make(&desk.admin, "Standard", office_hours()).await;
    for as_the_core_wrote in [
        "UPDATE tickets SET sla_version_id = (SELECT id FROM sla_versions)",
        "INSERT INTO ticket_deadlines
             (ticket_id, kind, started_at, working_seconds, at_all_hours, due_at)
         SELECT id, 'solution', '2026-03-02T09:00:00Z', 102600, false, '2026-03-05T09:00:00Z'
         FROM tickets",
    ] {
        sqlx::query(as_the_core_wrote).execute(&db).await.unwrap();
    }
    migrator.run(&db).await.unwrap();

    let running = format!("Standard 1: solution by {DUE} running");
    assert_eq!(desk.stands(number).await, running);
    let uri = format!("/api/tickets/{number}/replies");
    let reply = json!({"body": "Restart it.", "to": ADA, "then": "open"});
    let (status, answer) = desk.admin.call("POST", &uri, Some(reply)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    assert_eq!(desk.stands(number).await, running);
}

/// While a ticket waits, for whichever reason, its solution deadline is stopped, with no due instant
/// however long the wait; back in Open it is due after what was left, counted in the coverage of the
/// version the ticket took, though its SLA was edited and retired meanwhile. Put in Waiting on
/// Tuesday at 10:00, after nine hours and a half, it has 19 hours left on Thursday at 12:00: six of
/// that day, nine and a half of Friday and three and a half of Monday, until 12:00.
#[sqlx::test]
async fn the_solution_time_stops_while_the_ticket_waits(db: PgPool) {
    let desk = Desk::new(db).await;
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let mut tickets = Vec::new();
    for _ in 0..3 {
        tickets.push(desk.opens(desk.brightfield).await);
    }
    desk.at("2026-03-03T09:00:00Z");
    for (&number, (reason, date)) in tickets.iter().zip([
        ("customer", None),
        ("third_party", None),
        ("agreed_intervention", Some("2026-03-05")),
    ]) {
        desk.waits_for(number, reason, date).await;
    }
    desk.all_stand(&tickets, "stopped").await;
    assert_eq!(desk.nearest(tickets[0]).await, None);

    let uri = format!("/api/slas/{standard}/versions");
    let edit = Some(solution_in(1, "hours", true));
    let (status, answer) = desk.admin.call("POST", &uri, edit).await;
    assert!(status.is_success(), "{answer}");
    let other = make(&desk.admin, "Other", office_hours()).await;
    for uri in [
        format!("/api/slas/{other}/default"),
        format!("/api/slas/{standard}/retire"),
    ] {
        desk.admin.does("POST", &uri, json!({}), DONE).await;
    }

    // Past when it was due.
    desk.at("2026-03-05T11:00:00Z");
    desk.all_stand(&tickets, "stopped").await;
    for &number in &tickets {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&tickets, "by 2026-03-09T11:00:00Z running")
        .await;
    assert_eq!(
        desk.nearest(tickets[0]).await.as_deref(),
        Some("solution"),
        "it has a due instant again"
    );
}

/// Each wait stops the time again, and only the time between them is used. Two hours of Monday,
/// until 12:00, leave 26 and a half; the ticket is open again that evening, out of the coverage: due
/// after Tuesday, Wednesday and seven and a half hours of Thursday, at 16:00. Waiting again on
/// Wednesday at 09:30, it has 16 left, which what it waits for, changed meanwhile, does not touch;
/// open again on Saturday, it is due after Monday and six and a half hours of Tuesday, at 15:00. It is
/// at risk with less than 7:07:30 left, from 17:22:30 on Monday, and, missed, does not stop.
#[sqlx::test]
async fn several_waits_use_only_the_time_between_them(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    desk.at("2026-03-02T11:00:00Z");
    desk.admin.moves(number, "waiting").await;
    desk.at("2026-03-02T19:00:00Z");
    desk.admin.moves(number, "open").await;
    desk.all_stand(&[number], "by 2026-03-05T15:00:00Z running")
        .await;

    desk.at("2026-03-04T08:30:00Z");
    desk.admin.moves(number, "waiting").await;
    desk.at("2026-03-06T09:00:00Z");
    desk.waits_for(number, "third_party", None).await;
    desk.all_stand(&[number], "stopped").await;
    desk.at("2026-03-07T11:00:00Z");
    desk.admin.moves(number, "open").await;
    for (instant, state) in [
        ("2026-03-09T16:22:30Z", "running"),
        ("2026-03-09T16:22:31Z", "at_risk"),
        ("2026-03-10T14:00:00Z", "at_risk"),
        ("2026-03-10T14:00:01Z", "missed"),
    ] {
        desk.at(instant);
        desk.all_stand(&[number], &format!("by 2026-03-10T14:00:00Z {state}"))
            .await;
    }
    desk.admin.moves(number, "waiting").await;
    desk.all_stand(&[number], "by 2026-03-10T14:00:00Z missed")
        .await;
}

/// A time that counts at all hours stops while the ticket waits as well, and runs on by the clock,
/// also with settings the core does not know: put in Waiting after six hours of 24, it is due 18
/// hours after it is open again. One put in Waiting at its due instant has nothing left: it is due
/// as it is open again.
#[sqlx::test]
async fn a_time_at_all_hours_stops_too(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", solution_in(24, "hours", true)).await;
    let number = desk.opens(desk.brightfield).await;
    let at_the_end = desk.opens(desk.brightfield).await;
    forget_the_time_zone(&db).await;
    desk.at("2026-03-02T15:00:00Z");
    desk.admin.moves(number, "waiting").await;
    desk.at("2026-03-03T09:00:00Z");
    desk.admin.moves(at_the_end, "waiting").await;
    desk.at("2026-03-07T11:00:00Z");
    desk.all_stand(&[number, at_the_end], "stopped").await;
    for number in [number, at_the_end] {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[number], "by 2026-03-08T05:00:00Z running")
        .await;
    desk.all_stand(&[at_the_end], "by 2026-03-07T11:00:00Z at_risk")
        .await;
    desk.at("2026-03-07T11:00:01Z");
    desk.all_stand(&[at_the_end], "by 2026-03-07T11:00:00Z missed")
        .await;
}

/// The solution time of a reopened ticket runs on without the time it spent resolved, and the
/// ticket is judged at its last solution. Resolved on Tuesday at 10:00, with 19 hours left, and
/// reopened two hours later, it is due two hours of coverage later than it was, on Thursday at 12:00;
/// reopened on Friday at 10:00, past when it was due, after eight hours of that day, Monday, and an
/// hour and a half of Tuesday, at 10:00.
#[sqlx::test]
async fn a_reopened_ticket_is_judged_at_its_last_solution(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let open = async || desk.opens(desk.brightfield).await;
    let (before, after, closed) = (open().await, open().await, open().await);
    let all = [before, after, closed];
    desk.at("2026-03-03T09:00:00Z");
    for number in all {
        desk.admin.moves(number, "resolved").await;
    }
    desk.all_stand(&all, &format!("by {DUE} met")).await;

    desk.at("2026-03-03T11:00:00Z");
    desk.admin.moves(before, "open").await;
    desk.all_stand(&[before], "by 2026-03-05T11:00:00Z running")
        .await;
    assert_eq!(desk.nearest(before).await.as_deref(), Some("solution"));
    desk.at("2026-03-05T11:00:00Z");
    desk.admin.moves(before, "resolved").await;
    desk.all_stand(&[before], "by 2026-03-05T11:00:00Z met")
        .await;

    desk.at("2026-03-06T09:00:00Z");
    desk.all_stand(&[after, closed], &format!("by {DUE} met"))
        .await;
    for number in [after, closed] {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[after, closed], "by 2026-03-10T09:00:00Z running")
        .await;
    // Closed without another solution, it counts as neither met nor missed.
    desk.admin.moves_as_before(closed, "closed").await;
    desk.at("2026-03-10T09:00:01Z");
    desk.admin.moves(after, "resolved").await;
    desk.all_stand(&[after], "by 2026-03-10T09:00:00Z missed")
        .await;
    assert_eq!(desk.stands(closed).await, "Standard 1");
}

/// A ticket resolved while it waits meets its solution deadline, however long it waited, and has no
/// due instant until it is reopened; one put back from resolved in Waiting stops with what was left
/// as it was resolved. Both had 19 hours left, and are due as in the test before.
#[sqlx::test]
async fn a_wait_and_a_resolution_follow_each_other(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let waited = desk.opens(desk.brightfield).await;
    let resolved = desk.opens(desk.brightfield).await;
    desk.at("2026-03-03T09:00:00Z");
    desk.admin.moves(waited, "waiting").await;
    desk.admin.moves(resolved, "resolved").await;
    desk.at("2026-03-05T11:00:00Z");
    desk.admin.moves(waited, "resolved").await;
    desk.all_stand(&[waited], "met").await;
    desk.admin.moves(resolved, "waiting").await;
    desk.all_stand(&[resolved], "stopped").await;
    desk.at("2026-03-06T09:00:00Z");
    for number in [waited, resolved] {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[waited, resolved], "by 2026-03-10T09:00:00Z running")
        .await;
}

/// The time stops and runs on by every way a ticket waits or leaves Waiting: a reply that leaves it
/// waiting; the requester's message, by e-mail or in the portal, which reopens it, also from
/// resolved, or an agent attaching one from the inbox; the resolution of the children of a parent.
/// The first response time runs meanwhile, stopped by nothing.
#[sqlx::test]
async fn every_way_in_and_out_of_waiting_moves_the_solution_time(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(desk.state.clone());
    let mut tickets = Vec::new();
    for _ in 0..6 {
        tickets.push(desk.ada_writes().await);
    }
    let [mailed, resolved, in_the_portal, attached, child, unanswered] = tickets[..] else {
        unreachable!()
    };
    desk.at(REPLY_DUE);
    for number in &tickets[..5] {
        desk.replies(*number, "waiting").await;
    }
    desk.admin.moves(unanswered, "waiting").await;
    desk.replies(resolved, "resolved").await;
    let stands = async |number: i64, first: &str, solution: &str| {
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: first_response by {REPLY_DUE} {first}, solution {solution}"),
            "ticket {number}"
        );
    };
    for number in [mailed, in_the_portal, attached, child] {
        stands(number, "met", "stopped").await;
    }
    stands(resolved, "met", "met").await;
    stands(unanswered, "at_risk", "stopped").await;
    assert_eq!(
        desk.nearest(unanswered).await.as_deref(),
        Some("first_response")
    );

    // On Friday at 10:00, with 24 and a half hours left: 8 of that day, Monday, and 7 of Tuesday.
    desk.at("2026-03-06T09:00:00Z");
    for number in [mailed, resolved] {
        let first: String = sqlx::query_scalar(
            "SELECT m.rfc_message_id FROM messages m JOIN tickets t ON t.id = m.ticket_id
             WHERE t.number = $1 ORDER BY m.created_at LIMIT 1",
        )
        .bind(number)
        .fetch_one(&db)
        .await
        .unwrap();
        let answers = Some(format!("<{first}>"));
        let clock = &desk.state.clock;
        let subject = "Re: Printer jams";
        let joined = e_mail_by(clock, &db, ADA, "Ada", subject, answers.as_deref()).await;
        assert_eq!(joined, number);
    }
    ada.writes_in_the_portal(in_the_portal).await;
    let message = testing::inbox_message(&db, ADA).await;
    // Received by the test clock, and not by the database's.
    sqlx::query("UPDATE messages SET created_at = $2 WHERE id = $1")
        .bind(message)
        .bind(desk.state.clock.now() - time::Duration::HOUR)
        .execute(&db)
        .await
        .unwrap();
    let uri = format!("/api/inbox/{message}/attach");
    let body = json!({"ticket_number": attached});
    let (status, answer) = desk.admin.call("POST", &uri, Some(body)).await;
    assert!(status.is_success(), "{answer}");
    let parent = desk.opens(testing::help_desk(&db).await).await;
    testing::attach(&db, child, parent).await.unwrap();
    let uri = format!("/api/tickets/{parent}/resolve-children");
    let body = json!({"body": "It works again."});
    desk.admin.does("POST", &uri, body, StatusCode::OK).await;

    for number in [mailed, resolved, in_the_portal, attached] {
        stands(number, "met", "by 2026-03-10T14:30:00Z running").await;
    }
    stands(child, "met", "met").await;
    stands(unanswered, "missed", "stopped").await;
}

/// Closing a ticket that waits ends its solution deadline as neither met nor missed, however long it
/// waited: its time was not used up. One already past its due instant when the ticket started to
/// wait is missed.
#[sqlx::test]
async fn closing_a_waiting_ticket_ends_its_deadline(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let in_time = desk.opens(desk.brightfield).await;
    let late = desk.opens(desk.brightfield).await;
    desk.at(DUE);
    desk.admin.moves(in_time, "waiting").await;
    desk.at(LATE);
    desk.admin.moves(late, "waiting").await;
    for state in ["waiting", "closed"] {
        desk.at("2026-06-01T09:00:00Z");
        if state == "closed" {
            desk.admin.moves_as_before(in_time, "closed").await;
            desk.admin.moves_as_before(late, "closed").await;
            assert_eq!(desk.stands(in_time).await, "Standard 1");
        }
        desk.all_stand(&[late], &format!("by {DUE} missed")).await;
        assert_eq!(desk.nearest(in_time).await, None);
    }
}

/// When what is left cannot be counted, as with a time zone the core does not know any more, a ticket
/// changes state all the same, a requester's e-mail reopening it included, and the log says so. A
/// deadline that was running keeps its due instant while the ticket waits, and one that was stopped
/// stays so on the open ticket; each stops and runs on with the next wait once the settings are right.
#[sqlx::test]
async fn a_ticket_whose_time_left_cannot_be_counted_changes_state_all_the_same(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let stopped = desk.ada_writes().await;
    let running = desk.ada_writes().await;
    let first: String =
        sqlx::query_scalar("SELECT rfc_message_id FROM messages ORDER BY created_at LIMIT 1")
            .fetch_one(&db)
            .await
            .unwrap();
    desk.replies(running, "open").await;
    desk.replies(stopped, "open").await;
    desk.at("2026-03-03T09:00:00Z");
    desk.admin.moves(stopped, "waiting").await;
    forget_the_time_zone(&db).await;

    let logs = super::Logs::default();
    {
        let _capturing = logs.capture();
        let clock = &desk.state.clock;
        let answers = Some(format!("<{first}>"));
        let joined = e_mail_by(clock, &db, ADA, "Ada", "Re: it", answers.as_deref()).await;
        assert_eq!(joined, stopped);
        desk.admin.moves(running, "waiting").await;
    }
    let told = logs.text();
    for number in [stopped, running] {
        let named = format!("ticket={number} deadline=Solution sla_version=");
        assert!(told.contains(&named), "{told}");
    }
    let state = async |number: i64| {
        let ticket = desk.admin.get(&format!("/api/tickets/{number}")).await;
        ticket["state"].as_str().unwrap().to_owned()
    };
    assert_eq!(state(stopped).await, "open");
    assert_eq!(state(running).await, "waiting");
    let stands = async |number: i64, solution: &str| {
        let stands = desk.stands(number).await;
        assert!(
            stands.ends_with(&format!(" met, solution {solution}")),
            "{stands}"
        );
    };
    stands(stopped, "stopped").await;
    stands(running, &format!("by {DUE} running")).await;

    // The time zone set again: open on Thursday at 12:00, one has the 19 hours left of when it
    // stopped, the other the 18 of when it waits again.
    desk.threshold(25).await;
    desk.admin.moves(running, "open").await;
    desk.at("2026-03-03T10:00:00Z");
    desk.admin.moves(running, "waiting").await;
    desk.admin.moves(stopped, "waiting").await;
    desk.at("2026-03-05T11:00:00Z");
    for (number, due) in [
        (stopped, "2026-03-09T11:00:00Z"),
        (running, "2026-03-09T10:00:00Z"),
    ] {
        desk.admin.moves(number, "open").await;
        stands(number, &format!("by {due} running")).await;
    }
}

/// A ticket reopened when what is left cannot be counted stays met at its first solution, however late
/// the second. Reopened once more with the settings right, it runs on with the 19 hours left at the
/// first: from Friday at 10:00, until Tuesday at 10:00.
#[sqlx::test]
async fn a_reopened_ticket_whose_time_left_cannot_be_counted_stays_met(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    desk.at("2026-03-03T09:00:00Z");
    desk.admin.moves(number, "resolved").await;
    forget_the_time_zone(&db).await;
    let logs = super::Logs::default();
    {
        let _capturing = logs.capture();
        desk.admin.moves(number, "open").await;
    }
    let told = logs.text();
    let named = format!("ticket={number} deadline=Solution sla_version=");
    assert!(told.contains(&named), "{told}");
    let met = format!("by {DUE} met");
    desk.all_stand(&[number], &met).await;
    desk.at("2026-03-06T08:00:00Z");
    desk.admin.moves(number, "resolved").await;
    desk.all_stand(&[number], &met).await;

    desk.threshold(25).await;
    desk.at("2026-03-06T09:00:00Z");
    desk.admin.moves(number, "open").await;
    desk.all_stand(&[number], "by 2026-03-10T09:00:00Z running")
        .await;
}

/// An agent and a requester's message that reopen a waiting ticket at the same moment count what was
/// left once, whichever comes first.
#[sqlx::test]
async fn changes_of_state_that_cross_move_the_time_once(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let ada = Client::requester(&db, ADA)
        .await
        .in_state(desk.state.clone());
    let tickets = [desk.ada_writes().await, desk.ada_writes().await];
    desk.at("2026-03-03T09:00:00Z");
    for number in tickets {
        desk.replies(number, "waiting").await;
    }
    desk.at("2026-03-05T11:00:00Z");
    for (number, agent_first) in tickets.into_iter().zip([true, false]) {
        let id = super::ticket_id(&db, number).await;
        let state = format!("/api/tickets/{number}/state");
        let messages = format!("/api/portal/tickets/{number}/messages");
        let (agent, requester) = crossed(
            &db,
            ("SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE", id),
            agent_first,
            desk.admin
                .call("PUT", &state, Some(json!({"state": "open"}))),
            ada.call("POST", &messages, Some(json!({"body": "It still jams."}))),
        )
        .await;
        assert_eq!(agent.0, DONE, "{}", agent.1);
        assert_eq!(requester.0, StatusCode::CREATED, "{}", requester.1);
        let stands = desk.stands(number).await;
        assert!(
            stands.ends_with("solution by 2026-03-09T11:00:00Z running"),
            "{stands}"
        );
    }
}

/// At the upgrade the deadlines of the tickets closed before it end as they read until then, the
/// others stay as they are, and every ticket goes on: one that waits keeps its due instant until it
/// next changes state, and stops from its next wait on.
#[sqlx::test(migrations = false)]
async fn the_upgrade_ends_the_deadlines_of_closed_tickets(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "deadlines stop and end with the ticket")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    testing::let_tickets_change_past_the_core(&db).await;
    let rows = [
        // The ticket's state, since when, and when its solution deadline ended.
        ("closed", DUE, None),
        ("closed", LATE, None),
        ("closed", "2026-03-06T09:00:00Z", Some((LATE, "missed"))),
        ("resolved", DUE, Some((DUE, "met"))),
        ("waiting", "2026-03-03T09:00:00Z", None),
        ("open", "2026-03-02T09:00:00Z", None),
    ];
    let mut tickets = Vec::new();
    for (i, (state, since, ended)) in rows.into_iter().enumerate() {
        let mail = format!("<{i}@mail.test>");
        let number = testing::ticket(&db, desk.brightfield, None, &mail).await;
        let reason = (state == "waiting").then_some("customer");
        sqlx::query(
            "UPDATE tickets SET state = $2, waiting_reason = $3, turn_since = $4::text::timestamptz,
                    created_at = '2026-03-02T09:00:00Z',
                    sla_version_id = (SELECT id FROM sla_versions)
             WHERE number = $1",
        )
        .bind(number)
        .bind(state)
        .bind(reason)
        .bind(since)
        .execute(&db)
        .await
        .unwrap();
        let (ended_at, outcome) = ended.unzip();
        sqlx::query(
            "INSERT INTO ticket_deadlines
                 (ticket_id, kind, started_at, working_seconds, at_all_hours, due_at,
                  ended_at, outcome)
             SELECT id, 'solution', '2026-03-02T09:00:00Z', 102600, false, '2026-03-05T09:00:00Z',
                    $2::text::timestamptz, $3
             FROM tickets WHERE number = $1",
        )
        .bind(number)
        .bind(ended_at)
        .bind(outcome)
        .execute(&db)
        .await
        .unwrap();
        tickets.push(number);
    }
    // Their messages too were received by the test clock, and not by the database's.
    for past_the_core in [
        "UPDATE messages SET created_at = '2026-03-02T09:00:00Z'",
        "ALTER TABLE tickets ENABLE TRIGGER tickets_changes_are_in_their_history",
    ] {
        sqlx::query(past_the_core).execute(&db).await.unwrap();
    }
    migrator.run(&db).await.unwrap();

    let [in_time, late, missed, resolved, waiting, open] = tickets[..] else {
        unreachable!()
    };
    desk.at("2026-03-04T09:00:00Z");
    assert_eq!(desk.stands(in_time).await, "Standard 1");
    desk.all_stand(&[late, missed], &format!("by {DUE} missed"))
        .await;
    desk.all_stand(&[resolved], &format!("by {DUE} met")).await;
    desk.all_stand(&[waiting, open], &format!("by {DUE} running"))
        .await;

    desk.admin.moves(waiting, "open").await;
    desk.all_stand(&[waiting], &format!("by {DUE} running"))
        .await;
    // Stopped on Wednesday at 11:00 with eight hours and a half left, and open again on Thursday at
    // 10:00: eight are left of that day, and half an hour of Friday.
    desk.at("2026-03-04T10:00:00Z");
    for number in [waiting, open] {
        desk.admin.moves(number, "waiting").await;
    }
    desk.all_stand(&[waiting, open], "stopped").await;
    desk.at("2026-03-05T09:00:00Z");
    for number in [waiting, open] {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[waiting, open], "by 2026-03-06T08:00:00Z running")
        .await;
}

/// A change of priority starts the times of a ticket again from the change, with those its SLA gives
/// the new priority: the first response's too while no agent replied, in its own hour to answer, and
/// not once one has. A ticket opened by hand, whose requester awaits no reply, has none then either.
/// Each further change does the same, and the deadlines replaced before they were past are given no
/// more.
#[sqlx::test]
async fn a_change_of_priority_starts_the_times_again(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let waits_for_a_reply = desk.ada_writes().await;
    let replied = desk.ada_writes().await;
    let by_hand = desk.opens(desk.brightfield).await;
    desk.replies(replied, "open").await;

    desk.at("2026-03-02T10:00:00Z");
    for number in [waits_for_a_reply, replied, by_hand] {
        desk.gives(number, "high").await;
    }
    let solution = "solution by 2026-03-03T08:30:00Z running";
    assert_eq!(
        desk.stands(waits_for_a_reply).await,
        format!("Standard 1: first_response by 2026-03-02T11:00:00Z running, {solution}")
    );
    let nearest = desk.nearest(waits_for_a_reply).await;
    assert_eq!(nearest.as_deref(), Some("first_response"));
    assert_eq!(
        desk.stands(replied).await,
        format!("Standard 1: first_response by {REPLY_DUE} met, {solution}")
    );
    assert_eq!(desk.nearest(replied).await.as_deref(), Some("solution"));
    let by_hand_stands = format!("Standard 1: {solution}");
    assert_eq!(desk.stands(by_hand).await, by_hand_stands);

    desk.at("2026-03-02T10:30:00Z");
    desk.gives(waits_for_a_reply, "urgent").await;
    desk.at("2026-03-02T10:45:00Z");
    desk.gives(waits_for_a_reply, "low").await;
    // A day of nine hours and a half and five of them.
    let low = "first_response by 2026-03-03T10:45:00Z running, solution by 2026-03-09T10:45:00Z";
    assert_eq!(
        desk.stands(waits_for_a_reply).await,
        format!("Standard 1: {low} running")
    );
    desk.at("2026-03-03T10:45:00Z");
    desk.replies(waits_for_a_reply, "open").await;
    desk.at("2026-03-03T11:00:00Z");
    desk.gives(waits_for_a_reply, "urgent").await;
    assert_eq!(
        desk.stands(waits_for_a_reply).await,
        "Standard 1: first_response by 2026-03-03T10:45:00Z met, \
         solution by 2026-03-03T15:00:00Z running"
    );
}

/// A deadline missed before the priority changes stays missed, and is given beside the one that
/// starts then; one exactly at its due instant is not missed, and is given no more. The new ones are
/// judged by themselves.
#[sqlx::test]
async fn a_deadline_missed_before_a_change_of_priority_stays_missed(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let (on_time, late) = (desk.ada_writes().await, desk.ada_writes().await);
    desk.at(REPLY_DUE);
    desk.gives(on_time, "high").await;
    assert_eq!(
        desk.stands(on_time).await,
        "Standard 1: first_response by 2026-03-02T14:00:00Z running, \
         solution by 2026-03-03T11:30:00Z running"
    );
    desk.at(REPLY_LATE);
    desk.gives(late, "high").await;
    let missed = format!("Standard 1: first_response by {REPLY_DUE} missed");
    assert_eq!(
        desk.stands(late).await,
        format!(
            "{missed}, first_response by 2026-03-02T14:00:01Z running, \
             solution by 2026-03-03T11:30:01Z running"
        )
    );
    assert_eq!(desk.nearest(late).await.as_deref(), Some("first_response"));
    desk.at("2026-03-02T14:00:01Z");
    desk.replies(late, "open").await;
    let first = format!("{missed}, first_response by 2026-03-02T14:00:01Z met");
    assert_eq!(
        desk.stands(late).await,
        format!("{first}, solution by 2026-03-03T11:30:01Z running")
    );

    desk.at("2026-03-03T11:30:02Z");
    desk.gives(late, "urgent").await;
    let missed = format!("{first}, solution by 2026-03-03T11:30:01Z missed");
    let due = "solution by 2026-03-03T15:30:02Z";
    let running = format!("{missed}, {due} running");
    assert_eq!(desk.stands(late).await, running);
    assert_eq!(desk.nearest(late).await.as_deref(), Some("solution"));
    desk.at("2026-03-03T15:30:02Z");
    desk.admin.moves(late, "resolved").await;
    let met = format!("{missed}, {due} met");
    assert_eq!(desk.stands(late).await, met);
    // Reopened, the last one runs on, with none of its time left; the one missed does not.
    desk.at("2026-03-04T09:00:00Z");
    desk.admin.moves(late, "open").await;
    assert_eq!(
        desk.stands(late).await,
        format!("{missed}, solution by 2026-03-04T09:00:00Z at_risk")
    );
}

/// A change of priority takes the ticket's own SLA as it reads then, edited or retired since, also
/// when its customer has another one meanwhile. The priority the ticket has already, given again,
/// changes neither its SLA nor its deadlines, and a ticket without an SLA stays without.
#[sqlx::test]
async fn a_change_of_priority_takes_the_ticket_s_sla_as_it_reads(db: PgPool) {
    let desk = Desk::new(db).await;
    let without = desk.opens(desk.brightfield).await;
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    let mut edit = office_hours();
    edit["times"]["high"]["solution"] = json!({"amount": 2, "unit": "hours"});
    desk.edits(&standard, edit).await;
    let premium = make(&desk.admin, "Premium", solution_in(1, "hours", true)).await;
    for change in [
        format!("/api/slas/{premium}/default"),
        format!("/api/slas/{standard}/retire"),
    ] {
        desk.admin.does("POST", &change, json!({}), DONE).await;
    }

    desk.at("2026-03-03T09:00:00Z");
    desk.gives(number, "normal").await;
    let as_it_was = format!("Standard 1: solution by {DUE} running");
    assert_eq!(desk.stands(number).await, as_it_was);
    desk.gives(number, "high").await;
    let edited = "Standard 2: solution by 2026-03-03T11:00:00Z running";
    assert_eq!(desk.stands(number).await, edited);
    desk.gives(without, "high").await;
    assert_eq!(desk.stands(without).await, "no SLA");
}

/// A ticket's SLA is given with the times it gives the ticket's priority, as the version the ticket
/// took reads: whatever was edited since, until the priority changes. An agent limited to some
/// customers reads them on the tickets of those alone.
#[sqlx::test]
async fn a_ticket_s_sla_says_the_times_of_its_priority(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let mut content = office_hours();
    content["times"]["low"] = json!({});
    content["times"]["high"] = json!({"solution": {"amount": 6, "unit": "hours"},
                                      "at_all_hours": true});
    let standard = make(&desk.admin, "Standard", content.clone()).await;
    let number = desk.opens(desk.brightfield).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let elsewhere = desk.opens(oakmont).await;
    let only = CustomerAccess::Only([desk.brightfield].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &only)
        .await
        .in_state(desk.state.clone());
    content["times"]["normal"]["solution"] = json!({"amount": 1, "unit": "hours"});
    desk.edits(&standard, content).await;

    let times = async || {
        // The row of the list says the same.
        stands(&limited, number).await;
        limited.get(&format!("/api/tickets/{number}")).await["sla"]["times"].clone()
    };
    let four_hours = json!({"amount": 4, "unit": "hours"});
    let three_days = json!({"amount": 3, "unit": "working_days"});
    let normal = json!({"first_response": four_hours, "solution": three_days,
                        "at_all_hours": false});
    assert_eq!(times().await, normal);
    let high = json!({"first_response": null, "solution": {"amount": 6, "unit": "hours"},
                      "at_all_hours": true});
    desk.gives(number, "high").await;
    assert_eq!(times().await, high);
    let none = json!({"first_response": null, "solution": null, "at_all_hours": false});
    desk.gives(number, "low").await;
    assert_eq!(times().await, none);
    desk.gives(number, "normal").await;
    let one_hour = json!({"amount": 1, "unit": "hours"});
    assert_eq!(times().await["solution"], one_hour);

    let uri = format!("/api/tickets/{elsewhere}");
    limited
        .does("GET", &uri, json!({}), StatusCode::NOT_FOUND)
        .await;
}

/// A deadline to come says how much of its time is left as it counts it: in the coverage, where a
/// night takes nothing of it, or by the clock at all hours. One stopped, missed or met says nothing,
/// nor does one whose time left cannot be counted.
#[sqlx::test]
async fn a_deadline_to_come_says_how_much_of_its_time_is_left(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let night = json!({"solution": {"amount": 20, "unit": "hours"}});
    let on_call = desk.customer_with("Oakmont", "On call", night).await;
    let standard = make(&desk.admin, "Standard", solution_in(10, "hours", false)).await;
    let choice = json!({"choice": "named", "sla_id": standard});
    desk.chooses(choice).await;
    let only = CustomerAccess::Only([desk.brightfield, on_call].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &only)
        .await
        .in_state(desk.state.clone());
    let in_coverage = desk.opens(desk.brightfield).await;
    let by_the_clock = desk.opens(on_call).await;
    let left = async |number: i64| {
        // The row of the list says the same.
        stands(&limited, number).await;
        let ticket = limited.get(&format!("/api/tickets/{number}")).await;
        ticket["deadlines"][0]["seconds_left"].clone()
    };
    assert_eq!(left(in_coverage).await, 10 * 3600);
    assert_eq!(left(by_the_clock).await, 20 * 3600);
    // From closing time, at 18:00 in Rome, until 8:30 the coverage's stays at two hours.
    for evening in ["2026-03-02T17:00:00Z", "2026-03-03T03:00:00Z"] {
        desk.at(evening);
        assert_eq!(left(in_coverage).await, 2 * 3600, "{evening}");
    }
    assert_eq!(left(by_the_clock).await, 2 * 3600);

    desk.waits_for(in_coverage, "customer", None).await;
    assert_eq!(left(in_coverage).await, Value::Null, "stopped");
    desk.admin.moves(in_coverage, "open").await;
    desk.at("2026-03-03T05:00:01Z");
    assert_eq!(left(by_the_clock).await, Value::Null, "missed");
    forget_the_time_zone(&db).await;
    assert_eq!(left(in_coverage).await, Value::Null, "not countable");
    desk.admin.moves(in_coverage, "resolved").await;
    assert_eq!(left(in_coverage).await, Value::Null, "met");
}

/// A priority the SLA gives no time for leaves the ticket without a deadline, but for one missed
/// already, and one that has a time starts it, also on a ticket that had none; a first response an
/// agent gave while the ticket had no deadline for it is not asked for again.
#[sqlx::test]
async fn a_change_to_a_priority_without_a_time_leaves_no_deadline(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    let mut content = office_hours();
    content["times"]["low"] = json!({});
    make(&desk.admin, "Standard", content).await;
    let (replied, not_replied) = (desk.ada_writes().await, desk.ada_writes().await);
    desk.at(REPLY_DUE);
    desk.gives(replied, "low").await;
    assert_eq!(desk.stands(replied).await, "Standard 1");
    assert_eq!(desk.nearest(replied).await, None);
    desk.at(REPLY_LATE);
    desk.gives(not_replied, "low").await;
    let missed = format!("Standard 1: first_response by {REPLY_DUE} missed");
    assert_eq!(desk.stands(not_replied).await, missed);
    assert_eq!(desk.nearest(not_replied).await, None);
    desk.replies(replied, "waiting").await;
    for number in [replied, not_replied] {
        for state in ["open", "resolved", "open"] {
            desk.admin.moves_as_before(number, state).await;
        }
    }
    assert_eq!(desk.stands(replied).await, "Standard 1");
    assert_eq!(desk.stands(not_replied).await, missed);

    desk.at("2026-03-03T09:00:00Z");
    for number in [replied, not_replied] {
        desk.gives(number, "high").await;
    }
    let solution = "solution by 2026-03-03T17:00:00Z running";
    assert_eq!(
        desk.stands(replied).await,
        format!("Standard 1: {solution}")
    );
    assert_eq!(
        desk.stands(not_replied).await,
        format!("{missed}, first_response by 2026-03-03T10:00:00Z running, {solution}")
    );
}

/// The solution time that starts with a change of priority while the ticket waits is stopped until
/// the ticket is open again, and then has the whole time the new priority gives it: the first
/// response's, which never stops, runs from the change. One missed before the ticket waited stays
/// missed.
#[sqlx::test]
async fn a_change_of_priority_while_waiting_leaves_the_solution_time_stopped(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let (from_mail, late) = (desk.ada_writes().await, desk.opens(desk.brightfield).await);
    desk.at("2026-03-02T10:00:00Z");
    desk.waits_for(from_mail, "third_party", None).await;
    desk.at("2026-03-02T11:00:00Z");
    desk.gives(from_mail, "high").await;
    let first = "Standard 1: first_response by 2026-03-02T12:00:00Z";
    assert_eq!(
        desk.stands(from_mail).await,
        format!("{first} running, solution stopped")
    );
    // Given another reason to wait, it waits on.
    desk.waits_for(from_mail, "customer", None).await;
    desk.at("2026-03-03T09:00:00Z");
    desk.gives(from_mail, "urgent").await;
    desk.at("2026-03-03T09:15:00Z");
    desk.admin.moves(from_mail, "open").await;
    assert_eq!(
        desk.stands(from_mail).await,
        format!(
            "{first} missed, first_response by 2026-03-03T09:30:00Z running, \
             solution by 2026-03-03T13:15:00Z running"
        )
    );

    desk.at(LATE);
    desk.waits_for(late, "third_party", None).await;
    desk.gives(late, "high").await;
    let missed = format!("by {DUE} missed");
    desk.all_stand(&[late], &format!("{missed}, solution stopped"))
        .await;
    assert_eq!(desk.nearest(late).await, None);
    desk.at("2026-03-06T07:30:00Z");
    desk.admin.moves(late, "open").await;
    desk.all_stand(
        &[late],
        &format!("{missed}, solution by 2026-03-06T15:30:00Z running"),
    )
    .await;
}

/// A resolved ticket whose priority changes stays judged at the solution it had, and only the first
/// response nobody gave yet starts again. Reopened, or put in Waiting, it has the whole solution time
/// of the new priority, and the deadline it had before is not run on: none, when the new priority
/// gives no time. Resolved and reopened once more without a change, it runs on as ever.
#[sqlx::test]
async fn a_priority_changed_while_resolved_counts_once_the_ticket_is_reopened(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    let mut content = office_hours();
    content["times"]["low"] = json!({});
    make(&desk.admin, "Standard", content).await;
    let open = async || desk.opens(desk.brightfield).await;
    let [reopened, waits, closed, no_time] =
        [open().await, open().await, open().await, open().await];
    let from_mail = desk.ada_writes().await;
    let all = [reopened, waits, closed, no_time];
    desk.at("2026-03-02T10:00:00Z");
    for number in all.into_iter().chain([from_mail]) {
        desk.admin.moves_as_before(number, "resolved").await;
    }
    desk.at("2026-03-02T11:00:00Z");
    for number in [reopened, waits, closed, from_mail] {
        desk.gives(number, "high").await;
    }
    desk.gives(no_time, "low").await;
    desk.all_stand(&all, &format!("by {DUE} met")).await;
    assert_eq!(
        desk.stands(from_mail).await,
        format!(
            "Standard 1: solution by {DUE} met, first_response by 2026-03-02T12:00:00Z running"
        )
    );

    desk.at("2026-03-03T09:00:00Z");
    desk.admin.moves(closed, "closed").await;
    desk.all_stand(&[closed], &format!("by {DUE} met")).await;
    desk.admin.moves(no_time, "open").await;
    assert_eq!(desk.stands(no_time).await, "Standard 1");
    desk.admin.moves(reopened, "open").await;
    desk.all_stand(&[reopened], "by 2026-03-03T17:00:00Z running")
        .await;
    desk.admin.moves(waits, "waiting").await;
    desk.all_stand(&[waits], "stopped").await;

    desk.at("2026-03-03T10:00:00Z");
    desk.admin.moves(waits, "open").await;
    desk.all_stand(&[waits], "by 2026-03-04T08:30:00Z running")
        .await;
    for number in [reopened, no_time] {
        desk.admin.moves(number, "resolved").await;
    }
    desk.at("2026-03-03T12:00:00Z");
    for number in [reopened, no_time] {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[reopened], "by 2026-03-04T09:30:00Z running")
        .await;
    assert_eq!(desk.stands(no_time).await, "Standard 1");
}

/// A ticket resolved late whose priority changes then keeps the deadline it missed, and has another
/// one once it is reopened; reopened without a change it has none, and one changed after that.
#[sqlx::test]
async fn a_ticket_resolved_late_has_another_deadline_after_a_change(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let changed = desk.opens(desk.brightfield).await;
    let changed_later = desk.opens(desk.brightfield).await;
    let both = [changed, changed_later];
    desk.at(LATE);
    for number in both {
        desk.admin.moves(number, "resolved").await;
    }
    desk.gives(changed, "high").await;
    let missed = format!("by {DUE} missed");
    desk.all_stand(&both, &missed).await;
    desk.at("2026-03-06T07:30:00Z");
    for number in both {
        desk.admin.moves(number, "open").await;
    }
    desk.all_stand(&[changed_later], &missed).await;
    let another = format!("{missed}, solution by 2026-03-06T15:30:00Z running");
    desk.all_stand(&[changed], &another).await;
    desk.at("2026-03-06T08:00:00Z");
    desk.gives(changed_later, "high").await;
    let another = format!("{missed}, solution by 2026-03-06T16:00:00Z running");
    desk.all_stand(&[changed_later], &another).await;
}

/// A ticket that moves to another customer takes that customer's SLA from the move, and its times
/// start again under it: the default one, one by name, though retired, or none, from then on and also
/// when its priority changes. It is the SLA as it reads then, edited since it was made or since the
/// ticket had it before. What was missed stays missed, and whether one is at risk goes by the new
/// customer's threshold. An agent who sees only the new customer reads that customer's SLA alone.
#[sqlx::test]
async fn a_move_takes_the_sla_of_the_new_customer(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let brightfield = desk.brightfield;
    let without = desk.opens(brightfield).await;
    let standard = make(&desk.admin, "Standard", office_hours()).await;
    let hour = |amount: i32| json!({"amount": amount, "unit": "hours"});
    let times = json!({"first_response": hour(2), "solution": hour(24)});
    let oakmont = desk
        .customer_with("Oakmont", "Round the clock", times)
        .await;
    let slas = desk.admin.get("/api/slas").await;
    let mut slas = slas.as_array().unwrap().iter();
    let round_the_clock = slas.find(|sla| sla["name"] == "Round the clock").unwrap();
    let round_the_clock = round_the_clock["id"].as_str().unwrap();
    desk.edits(round_the_clock, solution_in(24, "hours", true))
        .await;
    let uri = format!("/api/slas/{round_the_clock}/retire");
    desk.admin.does("POST", &uri, json!({}), DONE).await;
    let no_sla = testing::customer(&db, "Fernhill").await;
    let uri = format!("/api/customers/{no_sla}/sla");
    desk.puts(&uri, json!({"choice": "none"})).await;
    let only = CustomerAccess::Only([oakmont].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &only)
        .await
        .in_state(desk.state.clone());
    let number = desk.opens(brightfield).await;

    desk.at("2026-03-02T20:00:00Z");
    for number in [number, without] {
        desk.moves_to(number, oakmont, "remove").await;
        let at_oakmont = "Round the clock 2: solution by 2026-03-03T20:00:00Z running";
        assert_eq!(desk.stands(number).await, at_oakmont);
        assert_eq!(stands(&limited, number).await, at_oakmont);
    }
    // At risk by the threshold of the customer it has now.
    let uri = format!("/api/customers/{oakmont}/sla-values");
    let values = json!({"deadlines_to_respect_percent": null, "at_risk_below_percent": 100});
    desk.puts(&uri, values).await;
    desk.at("2026-03-02T21:00:00Z");
    assert_eq!(
        desk.stands(number).await,
        "Round the clock 2: solution by 2026-03-03T20:00:00Z at_risk"
    );
    desk.at("2026-03-03T20:00:01Z");
    let missed = "solution by 2026-03-03T20:00:00Z missed";
    desk.moves_to(number, no_sla, "remove").await;
    assert_eq!(desk.stands(number).await, format!("no SLA: {missed}"));
    assert_eq!(desk.nearest(number).await, None);
    desk.gives(number, "high").await;
    assert_eq!(desk.stands(number).await, format!("no SLA: {missed}"));
    let mut edit = office_hours();
    edit["times"]["high"]["solution"] = hour(2);
    desk.edits(&standard, edit).await;
    desk.moves_to(number, brightfield, "remove").await;
    // At night: two hours from the next morning.
    assert_eq!(
        desk.stands(number).await,
        format!("Standard 2: {missed}, solution by 2026-03-04T09:30:00Z running")
    );
}

/// The tickets of a requester who moves to another customer, from one of them or from the
/// requester's page, each take its SLA in the state they are in: an open one starts its times again,
/// but for a first response given already; one that waits has the solution's stopped; one resolved
/// stays judged as it was until it is reopened; and one closed starts none, and keeps the deadlines
/// that ended with it.
#[sqlx::test]
async fn the_tickets_of_a_requester_who_moves_take_the_new_customer_s_sla(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let ada = testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let hour = |amount: i32| json!({"amount": amount, "unit": "hours"});
    let times = json!({"first_response": hour(2), "solution": hour(24)});
    let oakmont = desk
        .customer_with("Oakmont", "Round the clock", times)
        .await;
    let mut tickets = Vec::new();
    for state in ["open", "waiting", "resolved", "closed"] {
        let number = desk.ada_writes().await;
        desk.replies(number, state).await;
        tickets.push(number);
    }
    let not_replied = desk.ada_writes().await;
    let [open, waits, resolved, closed] = tickets[..] else {
        unreachable!()
    };
    // Resolved before it is closed.
    let solved = desk.ada_writes().await;
    desk.replies(solved, "resolved").await;
    desk.admin.moves(solved, "closed").await;

    let met = format!("first_response by {REPLY_DUE} met");
    let solution_met = format!("{met}, solution by {DUE} met");
    desk.at("2026-03-02T10:00:00Z");
    desk.moves_to(open, oakmont, "move").await;
    let running = "solution by 2026-03-03T10:00:00Z running";
    for (number, stands) in [
        (
            not_replied,
            format!("first_response by 2026-03-02T12:00:00Z running, {running}"),
        ),
        (open, format!("{met}, {running}")),
        (waits, format!("{met}, solution stopped")),
        (resolved, solution_met.clone()),
        (closed, met.clone()),
        (solved, solution_met),
    ] {
        assert_eq!(
            desk.stands(number).await,
            format!("Round the clock 1: {stands}"),
            "ticket {number}"
        );
    }

    let times = json!({"first_response": hour(2), "solution": hour(24)});
    let fernhill = desk.customer_with("Fernhill", "Day and night", times).await;
    desk.at("2026-03-02T11:00:00Z");
    desk.admin.moves(resolved, "open").await;
    let reopened = format!("Round the clock 1: {met}, solution by 2026-03-03T11:00:00Z running");
    assert_eq!(desk.stands(resolved).await, reopened);
    desk.admin.moves(resolved, "resolved").await;
    let uri = format!("/api/requesters/{ada}/move");
    let to = json!({"customer_id": fernhill});
    desk.admin.does("POST", &uri, to, StatusCode::OK).await;
    assert_eq!(
        desk.stands(not_replied).await,
        "Day and night 1: first_response by 2026-03-02T13:00:00Z running, \
         solution by 2026-03-03T11:00:00Z running"
    );
    assert_eq!(desk.stands(closed).await, format!("Day and night 1: {met}"));
}

/// A ticket an add-on opened never has an SLA: not after a change of priority, nor after a move to a
/// customer that has one.
#[sqlx::test]
async fn an_add_on_s_ticket_gets_no_sla_from_a_change(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&desk.admin, "Standard", office_hours()).await;
    let watchtower = addon(&db, &desk.admin, "watchtower", &[TICKETS_WRITE])
        .await
        .in_state(desk.state.clone());
    let body = json!({"customer_id": desk.brightfield, "title": "Disk full", "priority": "low"});
    let number = opened(&watchtower, "/api/addon/tickets", body).await;
    desk.gives(number, "urgent").await;
    assert_eq!(desk.stands(number).await, "no SLA");
    desk.moves_to(number, oakmont, "remove").await;
    assert_eq!(desk.stands(number).await, "no SLA");
}

/// A priority given by accepting an add-on's proposal starts the times again as one given by hand.
#[sqlx::test]
async fn an_accepted_priority_starts_the_times_again(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let assistant = addon(&db, &desk.admin, "assistant", &[PROPOSALS_WRITE])
        .await
        .in_state(desk.state.clone());
    let number = desk.opens(desk.brightfield).await;
    let proposal = json!({
        "ticket_number": number,
        "content": {"kind": "priority", "priority": "high"},
        "rationale": {"en": "Nobody can print.", "it": "Nessuno riesce a stampare."},
    });
    let uri = "/api/addon/proposals";
    let made = assistant
        .does("POST", uri, proposal, StatusCode::CREATED)
        .await;
    desk.at("2026-03-03T09:00:00Z");
    let uri = format!("/api/proposals/{}/accept", made["id"].as_str().unwrap());
    desk.admin
        .does("POST", &uri, json!({}), StatusCode::OK)
        .await;
    desk.all_stand(&[number], "by 2026-03-03T17:00:00Z running")
        .await;
}

/// When the new due instants cannot be worked out, the priority changes and the ticket moves all the
/// same: it goes without the deadlines, and the log says so, naming the ticket. What was missed stays,
/// and a later change with the settings right starts the times again.
#[sqlx::test]
async fn a_change_whose_deadlines_cannot_be_counted_is_made_all_the_same(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let (changed, moved) = (desk.ada_writes().await, desk.ada_writes().await);
    let reopened = desk.opens(desk.brightfield).await;
    desk.admin.moves(reopened, "resolved").await;
    desk.gives(reopened, "high").await;
    desk.at(REPLY_LATE);
    forget_the_time_zone(&db).await;
    let logs = super::Logs::default();
    {
        let _capturing = logs.capture();
        desk.gives(changed, "high").await;
        desk.moves_to(moved, oakmont, "remove").await;
        desk.admin.moves(reopened, "open").await;
    }
    let told = logs.text();
    for (number, deadline) in [
        (changed, "FirstResponse"),
        (changed, "Solution"),
        (moved, "FirstResponse"),
        (moved, "Solution"),
        (reopened, "Solution"),
    ] {
        let named = format!("ticket={number} deadline={deadline} ");
        assert!(told.contains(&named), "{told}");
    }
    let missed = format!("Standard 1: first_response by {REPLY_DUE} missed");
    for number in [changed, moved] {
        assert_eq!(desk.stands(number).await, missed);
    }
    assert_eq!(desk.stands(reopened).await, "Standard 1");

    desk.threshold(25).await;
    desk.at("2026-03-03T09:00:00Z");
    desk.gives(changed, "urgent").await;
    assert_eq!(
        desk.stands(changed).await,
        format!(
            "{missed}, first_response by 2026-03-03T09:30:00Z running, \
             solution by 2026-03-03T13:00:00Z running"
        )
    );
}

/// A reply and a change of priority at the same moment take their turn on the ticket: a reply that
/// comes first ends the first response of the old priority, one that comes second that of the new.
#[sqlx::test]
async fn a_reply_and_a_change_of_priority_that_cross_take_their_turn(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let tickets = [desk.ada_writes().await, desk.ada_writes().await];
    for (number, reply_first) in tickets.into_iter().zip([true, false]) {
        let id = super::ticket_id(&db, number).await;
        let replies = format!("/api/tickets/{number}/replies");
        let reply = json!({"body": "Restart it.", "then": "open"});
        let priority = format!("/api/tickets/{number}/priority");
        let (replied, changed) = crossed(
            &db,
            ("SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE", id),
            reply_first,
            desk.admin.call("POST", &replies, Some(reply)),
            desk.admin
                .call("PUT", &priority, Some(json!({"priority": "high"}))),
        )
        .await;
        assert_eq!(replied.0, StatusCode::ACCEPTED, "{}", replied.1);
        assert_eq!(changed.0, DONE, "{}", changed.1);
        let ticket = desk.admin.get(&format!("/api/tickets/{number}")).await;
        let deadlines = ticket["deadlines"].as_array().unwrap();
        let stand: Vec<_> = deadlines
            .iter()
            .map(|d| {
                // Up to the hour: the change that waited is some microseconds after the other, which
                // takes the end of its eight hours past the evening, to the morning after.
                let due = &d["due_at"].as_str().unwrap()[..13];
                format!(
                    "{} {due} {}",
                    d["kind"].as_str().unwrap(),
                    d["state"].as_str().unwrap()
                )
            })
            .collect();
        let reply_due = if reply_first {
            "2026-03-02T13"
        } else {
            "2026-03-02T10"
        };
        let first = format!("first_response {reply_due} met");
        assert_eq!(stand, [first.as_str(), "solution 2026-03-03T07 running"]);
    }
}
