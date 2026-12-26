//! A ticket's SLA and its deadlines (docs/domain-rules.md, "SLAs"; ADR 0019): the version of its
//! customer's SLA the ticket takes as it is opened, by each way of opening one; when its first
//! response and its solution are due, where each stands as time goes by, how it ends, and which of
//! the two is nearest. Read on the ticket and on its row of the ticket list, as agents read them.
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
use crate::tickets::{Opener, Opening, Priority, insert_opened};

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
struct Desk {
    db: PgPool,
    state: AppState,
    admin: Client,
    brightfield: Uuid,
}

impl Desk {
    async fn new(db: PgPool) -> Desk {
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
    fn at(&self, instant: &str) {
        let instant = OffsetDateTime::parse(instant, &Rfc3339).unwrap();
        let on = instant - self.state.clock.now();
        self.state.clock.advance(on.try_into().unwrap());
    }

    /// The number of a ticket the Administrator opens by hand for `customer`.
    async fn opens(&self, customer: Uuid) -> i64 {
        let body = json!({"customer_id": customer, "title": "VPN down"});
        opened(&self.admin, "/api/tickets", body).await
    }

    /// The number of the ticket an e-mail of Ada's opens.
    async fn ada_writes(&self) -> i64 {
        let clock = &self.state.clock;
        e_mail_by(clock, &self.db, ADA, "Ada Fenwright", "Printer jams", None).await
    }

    async fn puts(&self, uri: &str, body: Value) {
        self.admin.does("PUT", uri, body, DONE).await;
    }

    /// Gives Brightfield another SLA.
    async fn chooses(&self, choice: Value) {
        let uri = format!("/api/customers/{}/sla", self.brightfield);
        self.puts(&uri, choice).await;
    }

    async fn threshold(&self, percent: i16) {
        let settings = json!({"country": "IT", "time_zone": "Europe/Rome",
                              "deadlines_to_respect_percent": 90, "at_risk_below_percent": percent});
        self.puts("/api/sla-settings", settings).await;
    }

    async fn stands(&self, number: i64) -> String {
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
    async fn replies(&self, number: i64, then: &str) {
        let uri = format!("/api/tickets/{number}/replies");
        let reply = json!({"body": "Restart it.", "then": then});
        self.admin
            .does("POST", &uri, reply, StatusCode::ACCEPTED)
            .await;
    }
}

/// The SLA and the deadlines of ticket `number` as `agent` reads them, in a few words:
/// `Standard 1: solution by 2026-03-05T09:00:00Z running`; its row of the list says the same.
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
        let word = |field: &str| d[field].as_str().unwrap().to_owned();
        format!("{} by {} {}", word("kind"), word("due_at"), word("state"))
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
async fn forget_the_time_zone(db: &PgPool) {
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
/// of the week do not hold: until Monday the 9th at 10:00. Nothing that takes an SLA opens a
/// ticket at another priority than normal yet: the core is asked here.
#[sqlx::test]
async fn the_time_is_that_of_the_priority_the_ticket_is_opened_with(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    for (priority, due) in [
        (Priority::Urgent, "2026-03-02T13:00:00Z"),
        (Priority::Low, "2026-03-09T09:00:00Z"),
    ] {
        let mut tx = db.begin().await.unwrap();
        let opening = Opening {
            id: Uuid::new_v4(),
            opener: Opener::Agent,
            customer: desk.brightfield,
            requester: None,
            title: "VPN down",
            priority,
            topic: None,
            follows: None,
            at: desk.state.clock.now(),
        };
        let number = insert_opened(&mut tx, opening).await.unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: solution by {due} running"),
            "{priority:?}"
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

/// A deadline that ended stays as it ended when the ticket is reopened and resolved again: a
/// missed one is never rewritten, whatever happens to the ticket.
#[sqlx::test]
async fn an_ended_deadline_is_not_rewritten(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&desk.admin, "Standard", office_hours()).await;
    let in_time = desk.opens(desk.brightfield).await;
    let late = desk.opens(desk.brightfield).await;
    desk.admin.moves(in_time, "resolved").await;
    desk.at(LATE);
    desk.admin.moves(late, "resolved").await;
    for number in [in_time, late] {
        for state in ["open", "waiting", "resolved", "open"] {
            desk.admin.moves(number, state).await;
        }
        let uri = format!("/api/tickets/{number}/priority");
        desk.puts(&uri, json!({"priority": "urgent"})).await;
        let uri = format!("/api/tickets/{number}/customer");
        let to = json!({"customer_id": oakmont, "requester": "remove"});
        desk.admin.does("PUT", &uri, to, StatusCode::OK).await;
        desk.admin.moves(number, "closed").await;
    }
    let met = format!("Standard 1: solution by {DUE} met");
    assert_eq!(desk.stands(in_time).await, met);
    let missed = format!("Standard 1: solution by {DUE} missed");
    assert_eq!(desk.stands(late).await, missed);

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
    desk.admin.moves(in_time, "closed").await;
    assert_eq!(desk.stands(in_time).await, "Standard 1");
    desk.at(LATE);
    desk.admin.moves(late, "closed").await;
    for instant in [LATE, "2026-06-01T09:00:00Z"] {
        desk.at(instant);
        assert_eq!(desk.stands(in_time).await, "Standard 1");
        assert_eq!(
            desk.stands(late).await,
            format!("Standard 1: solution by {DUE} missed")
        );
    }
}

/// Until each has its own effect on deadlines, a wait, a change of priority and a move leave the
/// SLA the ticket took and its deadline as they were; the threshold is that of the customer the
/// ticket has.
#[sqlx::test]
async fn a_wait_a_priority_and_a_move_leave_the_deadline_as_it_was(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    make(&desk.admin, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield).await;
    let uri = format!("/api/customers/{oakmont}/sla-values");
    let values = json!({"deadlines_to_respect_percent": null, "at_risk_below_percent": 100});
    desk.puts(&uri, values).await;
    desk.at("2026-03-03T09:00:00Z");

    desk.admin.moves(number, "waiting").await;
    let uri = format!("/api/tickets/{number}/priority");
    desk.puts(&uri, json!({"priority": "urgent"})).await;
    let as_it_was = format!("Standard 1: solution by {DUE} running");
    assert_eq!(desk.stands(number).await, as_it_was);
    let uri = format!("/api/tickets/{number}/customer");
    let to = json!({"customer_id": oakmont, "requester": "remove"});
    desk.admin.does("PUT", &uri, to, StatusCode::OK).await;
    let at_risk = format!("Standard 1: solution by {DUE} at_risk");
    assert_eq!(desk.stands(number).await, at_risk);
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
        json!(["running", "at_risk", "missed", "met"])
    );
    assert_eq!(
        schemas["TicketDeadlineKind"]["enum"],
        json!(["first_response", "solution"])
    );
    let required = schemas["TicketDeadline"]["required"].as_array().unwrap();
    assert!(required.contains(&json!("nearest")), "{required:?}");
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
        desk.admin.moves(number, state).await;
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
/// does what is done to the ticket: a wait, a resolution, another priority or another customer.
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

    admin.moves(number, "waiting").await;
    let uri = format!("/api/tickets/{number}/priority");
    desk.puts(&uri, json!({"priority": "urgent"})).await;
    still("a wait and another priority").await;
    admin.moves(number, "resolved").await;
    let resolved =
        format!("Standard 1: first_response by {REPLY_DUE} running, solution by {DUE} met");
    assert_eq!(desk.stands(number).await, resolved);

    // Moved without its requester, it is replied to through the key requester it finds there.
    let oakmont = testing::customer(&db, "Oakmont").await;
    let otto = testing::requester(&db, oakmont, "otto@oakmont.test").await;
    crate::key_requesters::mark(&db, otto, Some("otto@oakmont.test"))
        .await
        .unwrap();
    let uri = format!("/api/tickets/{number}/customer");
    let to = json!({"customer_id": oakmont, "requester": "remove"});
    admin.does("PUT", &uri, to, StatusCode::OK).await;
    assert_eq!(desk.stands(number).await, resolved, "a move");
    desk.replies(number, "resolved").await;
    assert_eq!(
        desk.stands(number).await,
        format!("Standard 1: first_response by {REPLY_DUE} met, solution by {DUE} met")
    );
}

/// The message an agent sends as they resolve the children of a parent is a reply on each child it
/// is written on. A child resolved without one, its requester written to on another, got no reply:
/// its first response time runs on.
#[sqlx::test]
async fn resolving_the_children_replies_on_those_it_writes_on(db: PgPool) {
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
    for (number, first) in [(written_on, "met"), (other, "running")] {
        assert_eq!(
            desk.stands(number).await,
            format!("Standard 1: first_response by {REPLY_DUE} {first}, solution by {DUE} met")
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
        desk.admin.moves(number, "resolved").await;
    }
    desk.at(REPLY_DUE);
    for number in [in_time, resolved] {
        desk.admin.moves(number, "closed").await;
    }
    desk.at(REPLY_LATE);
    for number in [late, resolved_late] {
        desk.admin.moves(number, "closed").await;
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
        format!("Standard 1: first_response by {REPLY_DUE} met, solution by {DUE} running")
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
    desk.replies(replied, "waiting").await;
    assert_eq!(desk.nearest(replied).await, solution);
    desk.at(LATE);
    assert_eq!(
        desk.nearest(replied).await,
        solution,
        "missed, and not ended"
    );
    assert_eq!(desk.nearest(unanswered).await, first, "both missed");
    desk.admin.moves(unanswered, "resolved").await;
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
    let reply = json!({"body": "Restart it.", "to": ADA});
    let (status, answer) = desk.admin.call("POST", &uri, Some(reply)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{answer}");
    assert_eq!(desk.stands(number).await, running);
}
