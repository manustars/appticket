//! What the SLA tab of the statistics tells beside the shares (docs/domain-rules.md, "Statistics"; ADR
//! 0019): the open tickets by their nearest deadline, the deadlines missed one by one, the tickets whose
//! priority changed, those reopened, and the inbox messages sorted within the inbox time limit or past it
//! and still waiting, each for the customers of each agent's customer access.
//!
//! The help desk is in Rome, an hour ahead of UTC on these days of March 2026.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::inbox_time_limit::{count, listed, waits_in_the_inbox};
use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::statistics_sla::{at_all_hours, desk};
use super::{ADA, Client, addon, agent_with, before_the_upgrade};
use crate::addons::PROPOSALS_WRITE;
use crate::customer_access::CustomerAccess;
use crate::testing;

const ADMIN: &str = "marco@northgate.test";
const OTTO: &str = "otto@oakmont.test";
const LENA: &str = "lena@northgate.test";
const NADIA: &str = "nadia@northgate.test";

impl Desk {
    async fn limits_the_inbox(&self, limit: Value) {
        self.puts("/api/inbox-time-limit", json!({"limit": limit}))
            .await;
    }

    /// An e-mail of `from` arrives in the inbox at `instant` and waits there; its id.
    async fn receives(&self, from: &str, instant: &str) -> Uuid {
        self.at(instant);
        waits_in_the_inbox(&self.state.clock, &self.db, from).await
    }

    /// An e-mail of `from` arrives in the inbox at the first instant, and an agent sorts it as `path`
    /// does at the second.
    async fn sorts(&self, from: &str, [arrives, sorted]: [&str; 2], path: &str, body: Value) {
        let message = self.receives(from, arrives).await;
        self.at(sorted);
        let uri = format!("/api/inbox/{message}/{path}");
        let (status, answer) = self.admin().await.call("POST", &uri, Some(body)).await;
        assert!(status.is_success(), "{from} {path}: {status} {answer}");
    }

    async fn discards(&self, from: &str, instants: [&str; 2]) {
        self.sorts(from, instants, "discard", json!({})).await;
    }
}

/// The open tickets as the tab lists them: `3 solution at_risk 2026-03-03T13:00:00Z`.
fn now(sla: &Value) -> Vec<String> {
    let rows = sla["now"]["tickets"].as_array().unwrap();
    rows.iter()
        .map(|row| {
            let deadline = &row["deadline"];
            let word = |value: &Value| value.as_str().unwrap_or("-").to_owned();
            format!(
                "{} {} {} {}",
                row["number"],
                word(&deadline["kind"]),
                word(&deadline["state"]),
                word(&deadline["due_at"])
            )
        })
        .collect()
}

/// The deadlines missed as the tab lists them: which, by how many seconds and when it ended.
fn missed(sla: &Value) -> Vec<(i64, &str, Option<i64>, Option<&str>)> {
    let rows = sla["missed_deadlines"].as_array().unwrap();
    rows.iter()
        .map(|row| {
            (
                row["ticket_number"].as_i64().unwrap(),
                row["kind"].as_str().unwrap(),
                row["late_seconds"].as_i64(),
                row["ended_at"].as_str(),
            )
        })
        .collect()
}

/// A count and the one of the period before.
fn with_before(figure: &Value) -> (i64, Option<i64>) {
    (figure["value"].as_i64().unwrap(), figure["before"].as_i64())
}

/// The messages sorted in time of how many, in the period and in the one before: `1/2, 0/1`. Of the late
/// ones, those that still wait are told by [`still_waiting`].
fn sorted_in_time(sla: &Value) -> String {
    let inbox = &sla["inbox_sorted"];
    let of = |figure: &Value| format!("{}/{}", figure["within"], figure["of"]);
    format!("{}, {}", of(inbox), of(&inbox["before"]))
}

/// How many of the late messages still wait, in the period and in the one before: none of one that today is
/// not in.
fn still_waiting(sla: &Value) -> [Option<i64>; 2] {
    let inbox = &sla["inbox_sorted"];
    [inbox, &inbox["before"]].map(|figure| figure["still_waiting"].as_i64())
}

/// The tickets open now are listed by their nearest deadline, the one due first and past due
/// included, each with where that stands as the ticket itself says it; those whose only deadline is
/// stopped come last. A resolved ticket is not among them, also while it owes its first response. The
/// period changes nothing, and the filters do.
#[sqlx::test]
async fn the_open_tickets_are_listed_by_their_nearest_deadline(db: PgPool) {
    let desk = desk(db).await;
    let by_hand = desk.opens(desk.brightfield, "2026-03-03T07:00:00Z").await;
    desk.gives(by_hand, "urgent", "2026-03-03T07:30:00Z").await;
    let answered = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.replies(answered, "open", "2026-03-03T08:30:00Z").await;
    let stopped = desk.opens(desk.brightfield, "2026-03-03T08:45:00Z").await;
    desk.moves(stopped, &[("waiting", "2026-03-03T10:00:00Z")])
        .await;
    let unanswered = desk.writes(ADA, "2026-03-03T09:00:00Z").await;
    // Its first response time runs while the solution's is stopped.
    let waiting = desk.writes(ADA, "2026-03-03T10:00:00Z").await;
    desk.moves(waiting, &[("waiting", "2026-03-03T10:30:00Z")])
        .await;
    let owes_a_reply = desk.writes(ADA, "2026-03-03T09:00:00Z").await;
    desk.moves(owes_a_reply, &[("resolved", "2026-03-03T10:00:00Z")])
        .await;
    desk.at("2026-03-03T12:15:00Z");

    let sla = desk.sla("from=2026-01-01&to=2026-01-31").await;
    assert_eq!(
        now(&sla),
        [
            format!("{by_hand} solution missed 2026-03-03T11:30:00Z"),
            format!("{unanswered} first_response at_risk 2026-03-03T13:00:00Z"),
            format!("{waiting} first_response running 2026-03-03T14:00:00Z"),
            format!("{answered} solution running 2026-03-04T08:00:00Z"),
            format!("{stopped} solution stopped -"),
        ]
    );
    assert_eq!(sla["now"]["of"], 5);
    let first = &sla["now"]["tickets"][0];
    assert_eq!(
        [&first["title"], &first["customer_name"], &first["priority"]],
        ["VPN down", "Brightfield", "urgent"]
    );
    assert_eq!(sla["missed_deadlines"], json!([]));

    let urgent = desk.sla("priority=urgent").await;
    assert_eq!(urgent["now"]["of"], 1);
    assert_eq!(now(&urgent).len(), 1);
    let none = desk.sla(&format!("customer={}", Uuid::new_v4())).await;
    assert_eq!(none["now"], json!({"of": 0, "tickets": []}));
}

/// Of many tickets each list has the first 100, by its own order whatever theirs, and says how many
/// there are in all.
#[sqlx::test]
async fn a_long_list_is_cut_and_says_how_many_there_are(db: PgPool) {
    let desk = desk(db).await;
    // 230 tickets, the first opened due last: at 03:50, and the last one at 00:01.
    sqlx::query(
        "WITH opened AS (
             INSERT INTO tickets (id, origin, customer_id, title)
             SELECT gen_random_uuid(), 'agent', $1, 'Disk full' FROM generate_series(1, 230)
             RETURNING id, number
         )
         INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds, at_all_hours,
                                       due_at)
         SELECT id, 'solution', '2026-03-02T23:00:00Z', 3600, true,
                timestamptz '2026-03-03T00:00:00Z'
                + interval '1 minute' * row_number() OVER (ORDER BY number DESC)
         FROM opened ORDER BY number",
    )
    .bind(desk.brightfield)
    .execute(&desk.db)
    .await
    .unwrap();
    desk.at("2026-03-03T10:00:00Z");
    let sla = desk.sla("period=7d").await;

    assert_eq!(sla["missed"]["value"], 230);
    let missed = missed(&sla);
    assert_eq!(missed.len(), 100);
    assert_eq!(missed[0].2, Some(10 * 3600 - 60));
    assert_eq!(missed[99].2, Some(10 * 3600 - 100 * 60));

    assert_eq!(sla["now"]["of"], 230);
    let now = now(&sla);
    assert_eq!(now.len(), 100);
    assert!(now[0].ends_with("solution missed 2026-03-03T00:01:00Z"));
    assert!(now[99].ends_with("solution missed 2026-03-03T01:40:00Z"));
}

/// Each deadline that the figure counts as missed is listed, the most late first, with by how much it was
/// late: in the hours of its SLA, where none may have gone by, and by the clock for one that
/// counts at all hours; until now for one that has not ended. Where those hours cannot be counted, it
/// is listed without it, after the others.
#[sqlx::test]
async fn the_deadlines_missed_are_listed_with_by_how_much_they_were_late(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut content = office_hours();
    content["times"]["urgent"] = at_all_hours()["times"]["urgent"].clone();
    make(&desk.admin().await, "Standard", content).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    // From 14:00 to the closing at 18:00 on Friday, and replied to after it.
    let evening = desk.writes(ADA, "2026-03-06T13:00:00Z").await;
    desk.replies(evening, "open", "2026-03-06T18:00:00Z").await;
    // Three hours on Friday and one on Monday, until 9:30, and replied to at 10:45.
    let monday = desk.writes(ADA, "2026-03-06T14:00:00Z").await;
    let on_saturday = desk.opens(desk.brightfield, "2026-03-07T07:00:00Z").await;
    desk.gives(on_saturday, "urgent", "2026-03-07T08:00:00Z")
        .await;
    let in_time = desk.writes(ADA, "2026-03-09T08:00:00Z").await;
    desk.replies(in_time, "open", "2026-03-09T08:30:00Z").await;
    desk.replies(monday, "open", "2026-03-09T09:45:00Z").await;
    desk.at("2026-03-09T12:00:00Z");

    let period = "from=2026-03-06&to=2026-03-09";
    let sla = desk.sla(period).await;
    let (evening_ended, monday_ended) =
        (Some("2026-03-06T18:00:00Z"), Some("2026-03-09T09:45:00Z"));
    assert_eq!(sla["missed"]["value"], 3);
    assert_eq!(
        missed(&sla),
        [
            (on_saturday, "solution", Some(48 * 3600), None),
            (monday, "first_response", Some(75 * 60), monday_ended),
            (evening, "first_response", Some(0), evening_ended),
        ]
    );
    let row = &sla["missed_deadlines"][1];
    assert_eq!(row["due_at"], "2026-03-09T08:30:00Z");
    assert_eq!(
        [&row["title"], &row["customer_name"], &row["priority"]],
        ["Printer", "Brightfield", "normal"]
    );

    let by_the_clock = |at: usize| sla["missed_deadlines"][at]["at_all_hours"] == true;
    assert_eq!([0, 1, 2].map(by_the_clock), [true, false, false]);

    let friday = desk.sla("from=2026-03-06&to=2026-03-06").await;
    assert_eq!(
        missed(&friday),
        [(evening, "first_response", Some(0), evening_ended)]
    );

    // A country the core does not know, as after going back to an older one.
    sqlx::raw_sql(
        "ALTER TABLE installation_settings DROP CONSTRAINT installation_settings_country_check;
         UPDATE installation_settings SET country = 'XX'",
    )
    .execute(&desk.db)
    .await
    .unwrap();
    assert_eq!(
        missed(&desk.sla(period).await),
        [
            (on_saturday, "solution", Some(48 * 3600), None),
            (evening, "first_response", None, evening_ended),
            (monday, "first_response", None, monday_ended),
        ]
    );
}

/// By how much a deadline was late stays what it was in the hours it was given in, whatever becomes of
/// its ticket: moved to a customer whose SLA counts every hour or to one without an SLA, or given
/// another priority after its SLA was edited; and whichever SLA is the default since.
#[sqlx::test]
async fn how_late_a_deadline_was_stays_in_the_hours_it_was_given_in(db: PgPool) {
    let desk = Desk::new(db).await;
    let admin = desk.admin().await;
    let standard = make(&admin, "Standard", office_hours()).await;
    let mut every_hour = office_hours();
    let days = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
        "sunday",
    ];
    every_hour["coverage"] = days
        .map(|day| json!({"day": day, "opens": "00:00", "closes": "00:00"}))
        .into_iter()
        .collect();
    let always = make(&admin, "Always", every_hour.clone()).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let harbor = testing::customer(&desk.db, "Harbor Lane").await;
    let choice = json!({"choice": "named", "sla_id": always});
    desk.puts(&format!("/api/customers/{oakmont}/sla"), choice)
        .await;
    let none = json!({"choice": "none"});
    desk.puts(&format!("/api/customers/{harbor}/sla"), none)
        .await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    // Due as Friday closes, and replied to half an hour after Monday opens.
    let mut tickets = Vec::new();
    for _ in 0..4 {
        tickets.push(desk.writes(ADA, "2026-03-06T13:00:00Z").await);
    }
    for number in &tickets {
        desk.replies(*number, "open", "2026-03-09T08:00:00Z").await;
    }
    let half_an_hour = |sla: &Value| {
        let missed = missed(sla);
        assert!(missed.iter().all(|row| row.2 == Some(1800)), "{missed:?}");
        let mut numbers: Vec<i64> = missed.iter().map(|row| row.0).collect();
        numbers.sort_unstable();
        numbers
    };
    let period = "from=2026-03-06&to=2026-03-09";
    assert_eq!(half_an_hour(&desk.sla(period).await), tickets);

    let [to_oakmont, to_harbor, edited, _] = tickets[..] else {
        unreachable!("four were opened");
    };
    let admin = desk.admin().await;
    let edit = format!("/api/slas/{standard}/versions");
    let (status, answer) = admin.call("POST", &edit, Some(every_hour)).await;
    assert!(status.is_success(), "{status} {answer}");
    desk.gives(edited, "low", "2026-03-09T08:05:00Z").await;
    for (number, customer) in [(to_oakmont, oakmont), (to_harbor, harbor)] {
        let uri = format!("/api/tickets/{number}/customer");
        let to = json!({"customer_id": customer, "requester": "remove"});
        let (status, answer) = admin.call("PUT", &uri, Some(to)).await;
        assert!(status.is_success(), "{status} {answer}");
    }
    let default = format!("/api/slas/{always}/default");
    let (status, answer) = admin.call("POST", &default, None).await;
    assert!(status.is_success(), "{status} {answer}");
    assert_eq!(half_an_hour(&desk.sla(period).await), tickets);
    let of_harbor = desk.sla(&format!("{period}&customer={harbor}")).await;
    assert_eq!(half_an_hour(&of_harbor), [to_harbor]);
}

/// A deadline late by less than a second is late by one, and is not told as late only outside the hours
/// of its SLA.
#[sqlx::test]
async fn a_deadline_late_by_less_than_a_second_is_late(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut content = office_hours();
    content["times"]["urgent"] = at_all_hours()["times"]["urgent"].clone();
    make(&desk.admin().await, "Standard", content).await;
    let by_the_clock = desk.opens(desk.brightfield, "2026-03-03T07:00:00Z").await;
    desk.gives(by_the_clock, "urgent", "2026-03-03T08:00:00Z")
        .await;
    let in_hours = desk.opens(desk.brightfield, "2026-03-03T07:00:00Z").await;
    desk.gives(in_hours, "high", "2026-03-03T08:00:00Z").await;
    let late = "2026-03-03T12:00:00.4Z";
    desk.moves(by_the_clock, &[("resolved", late)]).await;
    let late = "2026-03-03T16:00:00.4Z";
    desk.moves(in_hours, &[("resolved", late)]).await;

    let sla = desk.sla("from=2026-03-03&to=2026-03-03").await;
    let told: Vec<_> = missed(&sla).iter().map(|row| (row.0, row.2)).collect();
    assert_eq!(told, [(by_the_clock, Some(1)), (in_hours, Some(1))]);
}

/// The upgrade gives each deadline there is the version of an SLA its ticket has, one missed included,
/// which stays missed; one of a ticket without an SLA has none, and is counted by the default one.
#[sqlx::test(migrations = false)]
async fn the_deadlines_there_were_take_the_sla_of_their_ticket(db: PgPool) {
    let migrator = before_the_upgrade(&db, "what the sla figures count by").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let with = testing::ticket(&db, brightfield, None, "<one@mail.test>").await;
    let without = testing::ticket(&db, brightfield, None, "<two@mail.test>").await;
    let admin = Client::new(&db).await;
    make(&admin, "Standard", office_hours()).await;
    testing::let_tickets_change_past_the_core(&db).await;
    sqlx::query(
        "UPDATE tickets SET sla_version_id = (SELECT id FROM sla_versions) WHERE number = $1",
    )
    .bind(with)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds, at_all_hours,
                                       due_at, ended_at, outcome)
         SELECT id, 'solution', '2026-03-06T16:00:00Z', 3600, false, '2026-03-06T17:00:00Z',
                '2026-03-09T08:00:00Z', 'missed'
         FROM tickets",
    )
    .execute(&db)
    .await
    .unwrap();
    migrator.run(&db).await.unwrap();

    let counted: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT t.number, d.sla_version_id IS NOT NULL
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id ORDER BY t.number",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(counted, [(with, true), (without, false)]);
    let sla = admin
        .get("/api/statistics/sla?from=2026-03-06&to=2026-03-09")
        .await;
    let late: Vec<_> = missed(&sla).iter().map(|row| row.2).collect();
    assert_eq!(late, [Some(1800), Some(1800)]);
    let changed = sqlx::query("UPDATE ticket_deadlines SET outcome = 'met'")
        .execute(&db)
        .await;
    assert!(changed.is_err(), "a missed deadline stays missed");
}

/// The tickets whose priority changed and those that left Resolved for Open or Waiting are counted by
/// when they did, once for the period however many times, beside the period before, also with no SLA.
/// Each is compared only when every such change was kept since the period before started.
#[sqlx::test]
async fn tickets_with_another_priority_and_reopened_are_counted_once(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut tickets = Vec::new();
    for _ in 0..6 {
        tickets.push(desk.opens(desk.brightfield, "2026-03-08T09:00:00Z").await);
    }
    let [in_both, once, after, twice, before_it, closed] = tickets[..] else {
        unreachable!("six were opened");
    };
    desk.gives(in_both, "high", "2026-03-09T10:00:00Z").await;
    desk.gives(in_both, "urgent", "2026-03-10T10:00:00Z").await;
    desk.gives(in_both, "low", "2026-03-10T11:00:00Z").await;
    desk.gives(once, "high", "2026-03-11T22:59:59Z").await;
    desk.gives(after, "high", "2026-03-11T23:00:00Z").await;
    // Reopened twice in the period, once to Waiting.
    let changes = [
        ("resolved", "2026-03-09T10:00:00Z"),
        ("open", "2026-03-10T10:00:00Z"),
        ("resolved", "2026-03-10T11:00:00Z"),
        ("waiting", "2026-03-10T12:00:00Z"),
        ("open", "2026-03-10T13:00:00Z"),
    ];
    desk.moves(twice, &changes).await;
    let before = [
        ("resolved", "2026-03-08T10:00:00Z"),
        ("open", "2026-03-09T10:00:00Z"),
    ];
    desk.moves(before_it, &before).await;
    let and_closed = [
        ("resolved", "2026-03-10T10:00:00Z"),
        ("closed", "2026-03-10T11:00:00Z"),
    ];
    desk.moves(closed, &and_closed).await;
    desk.at("2026-03-13T10:00:00Z");

    let period = "from=2026-03-10&to=2026-03-11";
    let sla = desk.sla(period).await;
    assert_eq!(sla["default_sla"], Value::Null);
    assert_eq!(with_before(&sla["priority_changed"]), (2, Some(1)));
    assert_eq!(with_before(&sla["reopened"]), (1, Some(1)));
    assert_eq!(sla["priority_changed"]["complete_from"], Value::Null);
    let low = desk.sla(&format!("{period}&priority=low")).await;
    assert_eq!(with_before(&low["priority_changed"]), (1, Some(1)));
    assert_eq!(with_before(&low["reopened"]), (0, Some(0)));

    desk.keeps_changes_of_priority_since("2026-03-09T09:00:00Z")
        .await;
    let sla = desk.sla(period).await;
    assert_eq!(with_before(&sla["priority_changed"]), (2, None));
    assert_eq!(sla["priority_changed"]["complete_from"], "2026-03-10");
    assert_eq!(with_before(&sla["reopened"]), (1, Some(1)));
    assert_eq!(sla["reopened"]["complete_from"], Value::Null);
    desk.keeps_changes_of_state_since("2026-03-10T09:00:00Z")
        .await;
    let sla = desk.sla(period).await;
    assert_eq!(with_before(&sla["reopened"]), (1, None));
    assert_eq!(sla["reopened"]["complete_from"], "2026-03-11");
}

/// A message sorted counts by when it was, as sorted in time up to the instant the limit there was
/// then was used up, that instant included. One sorted while there was no limit counts nowhere, and a
/// limit set since changes nothing.
#[sqlx::test]
async fn a_message_counts_by_the_limit_there_was_as_it_was_sorted(db: PgPool) {
    let desk = Desk::new(db).await;
    let period = "from=2026-03-03&to=2026-03-04";
    assert_eq!(sorted_in_time(&desk.sla(period).await), "0/0, 0/0");
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let on_the_2nd = ["2026-03-02T09:00:00Z", "2026-03-02T09:30:00Z"];
    desk.discards("one@elsewhere.test", on_the_2nd).await;
    let just_in_time = ["2026-03-03T09:00:00Z", "2026-03-03T10:00:00Z"];
    desk.discards("two@elsewhere.test", just_in_time).await;
    let late = ["2026-03-03T09:00:00Z", "2026-03-03T10:00:01Z"];
    desk.discards("three@elsewhere.test", late).await;
    let from = |customer: Uuid| json!({"customer_id": customer});
    desk.sorts(
        "four@elsewhere.test",
        ["2026-03-04T09:00:00Z", "2026-03-04T09:10:00Z"],
        "ticket",
        from(desk.brightfield),
    )
    .await;
    // Still waiting, long past the limit, on a day after the period.
    desk.at("2026-03-03T09:00:00Z");
    waits_in_the_inbox(&desk.state.clock, &desk.db, "five@elsewhere.test").await;
    desk.limits_the_inbox(Value::Null).await;
    let without = ["2026-03-04T09:00:00Z", "2026-03-04T09:10:00Z"];
    desk.discards("six@elsewhere.test", without).await;

    desk.at("2026-03-05T10:00:00Z");
    let sla = desk.sla(period).await;
    assert_eq!(sorted_in_time(&sla), "2/3, 1/1");
    assert_eq!(sla["inbox_sorted"]["percent"], 66);
    desk.limits_the_inbox(json!({"amount": 720, "unit": "hours"}))
        .await;
    assert_eq!(sorted_in_time(&desk.sla(period).await), "2/3, 1/1");

    // The one a ticket was opened from counts by that ticket, and one on no ticket by none.
    let of = async |filter: String| sorted_in_time(&desk.sla(&format!("{period}&{filter}")).await);
    assert_eq!(
        of(format!("customer={}", desk.brightfield)).await,
        "1/1, 0/0"
    );
    assert_eq!(of("origin=mail".into()).await, "1/1, 0/0");
    assert_eq!(of("priority=high".into()).await, "0/0, 0/0");
    // Of an agent it is not told, also with a message on their ticket: it is how fast work is done.
    let nina = agent_with(&desk.db, "nina@northgate.test", &[], &CustomerAccess::All).await;
    desk.puts(
        "/api/figures-per-agent",
        json!({"on": true, "acknowledged": true}),
    )
    .await;
    let of_nina = format!("agent={}", nina.agent);
    let opened = desk.admin().await.get("/api/tickets?origin=mail").await;
    let uri = format!("/api/tickets/{}/assignee", opened[0]["number"]);
    desk.puts(&uri, json!({"agent_id": nina.agent})).await;
    let sla = desk.sla(&format!("{period}&{of_nina}")).await;
    assert_eq!(sla["inbox_sorted"], Value::Null);
}

/// A message that still waits counts as not sorted in time as soon as it is past the limit, the instant it
/// should have been sorted by not included, on the day the figures are read: in a period that day is in,
/// and in the one before when it is in that one. Once sorted it counts on the day it was, and no more
/// on another.
#[sqlx::test]
async fn a_message_past_the_limit_counts_today_while_it_waits(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let in_time = ["2026-03-03T09:00:00Z", "2026-03-03T09:30:00Z"];
    desk.discards("one@elsewhere.test", in_time).await;
    let waits = desk
        .receives("two@elsewhere.test", "2026-03-03T10:00:00Z")
        .await;
    let the_3rd = "from=2026-03-03&to=2026-03-03";
    for (instant, sorted, waiting) in [
        ("2026-03-03T11:00:00Z", "1/1, 0/0", 0),
        ("2026-03-03T11:00:01Z", "1/2, 0/0", 1),
    ] {
        desk.at(instant);
        let sla = desk.sla(the_3rd).await;
        assert_eq!(sorted_in_time(&sla), sorted, "{instant}");
        assert_eq!(still_waiting(&sla), [Some(waiting), None], "{instant}");
    }

    desk.at("2026-03-04T12:00:00Z");
    let the_4th = "from=2026-03-04&to=2026-03-04";
    let the_5th = "from=2026-03-05&to=2026-03-05";
    for (period, sorted, waiting) in [
        (the_3rd, "1/1, 0/0", [None, None]),
        (the_4th, "0/1, 1/1", [Some(1), None]),
        (the_5th, "0/0, 0/1", [None, Some(1)]),
        ("period=7d", "1/2, 0/0", [Some(1), None]),
    ] {
        let sla = desk.sla(period).await;
        assert_eq!(sorted_in_time(&sla), sorted, "{period}");
        assert_eq!(still_waiting(&sla), waiting, "{period}");
    }
    assert_eq!(desk.sla(the_4th).await["inbox_sorted"]["percent"], 0);

    desk.at("2026-03-05T09:00:00Z");
    let uri = format!("/api/inbox/{waits}/discard");
    let (status, answer) = desk.admin().await.call("POST", &uri, Some(json!({}))).await;
    assert!(status.is_success(), "{status} {answer}");
    for (period, sorted, waiting) in [
        (the_4th, "0/0, 1/1", [None, None]),
        (the_5th, "0/1, 0/0", [Some(0), None]),
        ("period=7d", "1/2, 0/0", [Some(0), None]),
    ] {
        let sla = desk.sla(period).await;
        assert_eq!(sorted_in_time(&sla), sorted, "{period}");
        assert_eq!(still_waiting(&sla), waiting, "{period}");
    }
}

/// Whether a message that waits is late is judged by the limit and the default SLA there are as the
/// figures are read: one within the limit counts nowhere, and none does with no limit or with one that
/// cannot be counted.
#[sqlx::test]
async fn a_message_that_waits_counts_by_the_limit_there_is_now(db: PgPool) {
    let desk = Desk::new(db).await;
    // Friday at 17:30 in Rome, and then Sunday.
    desk.receives("one@elsewhere.test", "2026-03-06T16:30:00Z")
        .await;
    desk.at("2026-03-08T12:00:00Z");
    let figures = async || {
        let sla = desk.sla("period=7d").await;
        (sorted_in_time(&sla), still_waiting(&sla)[0])
    };
    let none = ("0/0, 0/0".to_owned(), Some(0));
    let late = ("0/1, 0/0".to_owned(), Some(1));
    assert_eq!(figures().await, none);
    for (hours, expected) in [(1, &late), (720, &none), (2, &late)] {
        desk.limits_the_inbox(json!({"amount": hours, "unit": "hours"}))
            .await;
        assert_eq!(&figures().await, expected, "{hours}");
    }
    desk.limits_the_inbox(Value::Null).await;
    assert_eq!(figures().await, none);

    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let admin = desk.admin().await;
    // Of its hour half went by on Friday, and the other half is Monday's.
    make(&admin, "Standard", office_hours()).await;
    assert_eq!(figures().await, none);
    let mut no_hours = at_all_hours();
    no_hours["coverage"] = json!([]);
    let never = make(&admin, "Never", no_hours).await;
    desk.at("2026-03-09T08:00:01Z");
    assert_eq!(figures().await, late);
    let uri = format!("/api/slas/{never}/default");
    let (status, answer) = desk.admin().await.call("POST", &uri, None).await;
    assert!(status.is_success(), "{status} {answer}");
    assert_eq!(figures().await, none);
}

/// Each agent's figures count the late messages that wait in the inbox as it shows it to them, and as many
/// as the inbox and its count say. The page's filters go by the customer a message is attributed to now;
/// it has no topic, priority or origin, whatever closed ticket it answers and whatever is proposed for it.
#[sqlx::test]
async fn the_late_messages_that_wait_are_those_the_inbox_shows(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    agent_with(&desk.db, NADIA, &[], &CustomerAccess::Only(vec![])).await;
    let ada = testing::requester(&desk.db, desk.brightfield, ADA).await;
    let otto = testing::requester(&desk.db, oakmont, OTTO).await;
    // What Ada writes next answers a ticket of hers that was closed.
    let closed = desk.writes(ADA, "2026-03-03T07:00:00Z").await;
    let changes = [
        ("resolved", "2026-03-03T07:10:00Z"),
        ("closed", "2026-03-03T07:20:00Z"),
    ];
    desk.moves(closed, &changes).await;
    for requester in [ada, otto] {
        crate::requesters::depart(&desk.db, requester)
            .await
            .unwrap();
    }
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let first: String = sqlx::query_scalar(
        "SELECT m.rfc_message_id FROM messages m JOIN tickets t ON t.id = m.ticket_id
         WHERE t.number = $1 AND m.direction = 'inbound'",
    )
    .bind(closed)
    .fetch_one(&desk.db)
    .await
    .unwrap();
    desk.at("2026-03-03T08:00:00Z");
    let raw = format!(
        "From: {ADA}\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <{}@mail.test>\r\n\
         In-Reply-To: <{first}>\r\nSubject: Printer\r\n\r\nIt jams again.\r\n",
        Uuid::new_v4()
    );
    let answer = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let mut tx = desk.db.begin().await.unwrap();
    let routed = crate::mail::route(&mut tx, &desk.state.clock, &answer).await;
    assert_eq!(routed.unwrap(), crate::mail::Routed::Inbox);
    tx.commit().await.unwrap();
    desk.receives("guest@elsewhere.test", "2026-03-03T08:00:00Z")
        .await;
    let otto_s = desk.receives(OTTO, "2026-03-03T08:00:00Z").await;
    // What an add-on proposes to do with a message, naming another customer, attributes it to nobody.
    let assistant = addon(
        &desk.db,
        &desk.admin().await,
        "assistant",
        &[PROPOSALS_WRITE],
    )
    .await
    .in_state(desk.state.clone());
    let to_brightfield =
        json!({"kind": "triage", "action": "open_ticket", "customer_id": desk.brightfield});
    let proposal =
        json!({"message_id": otto_s, "content": to_brightfield, "rationale": "Printers."});
    let made = StatusCode::CREATED;
    assistant
        .does("POST", "/api/addon/proposals", proposal, made)
        .await;
    // Within the limit still.
    desk.receives(ADA, "2026-03-03T09:00:00Z").await;
    desk.at("2026-03-03T09:30:00Z");
    let inbox = desk.admin().await.get("/api/inbox").await;
    assert_eq!(inbox[0]["answers_closed"]["number"], closed, "{inbox}");
    let proposed = |message: &&Value| !message["proposal"].is_null();
    assert_eq!(inbox.as_array().unwrap().iter().filter(proposed).count(), 1);

    let agrees = async |agent: &str, late: u64| {
        let client = desk.signed_in(agent).await;
        let sla = desk.sla_as(agent, "period=7d").await;
        assert_eq!(sorted_in_time(&sla), format!("0/{late}, 0/0"), "{agent}");
        assert_eq!(still_waiting(&sla)[0], Some(late as i64), "{agent}");
        assert_eq!(count(&client).await[2], late, "{agent}");
        assert_eq!(listed(&client).await[2], late, "{agent}");
    };
    agrees(ADMIN, 3).await;
    agrees(LENA, 1).await;
    agrees(NADIA, 0).await;

    let of = async |agent: &str, filter: &str| {
        let sla = desk.sla_as(agent, &format!("period=7d&{filter}")).await;
        (sorted_in_time(&sla), still_waiting(&sla)[0])
    };
    let late = |n: i64| (format!("0/{n}, 0/0"), Some(n));
    let of_brightfield = format!("customer={}", desk.brightfield);
    let of_oakmont = format!("customer={oakmont}");
    assert_eq!(of(ADMIN, &of_brightfield).await, late(1));
    assert_eq!(of(ADMIN, &of_oakmont).await, late(1));
    assert_eq!(of(LENA, &of_brightfield).await, late(1));
    assert_eq!(of(LENA, &of_oakmont).await, late(0));
    let topic = format!("topic={}", Uuid::new_v4());
    for filter in ["origin=mail", "priority=normal", &topic] {
        assert_eq!(of(ADMIN, filter).await, late(0), "{filter}");
    }

    // Who came back leads to nobody for certain: the inbox shows her messages to Lena no more.
    crate::requesters::bring_back(&desk.db, ada).await.unwrap();
    agrees(ADMIN, 3).await;
    agrees(LENA, 0).await;
    assert_eq!(of(ADMIN, &of_brightfield).await, late(0));
}

/// The inbox lists 200 messages at a time, and the statistics count every late one.
#[sqlx::test]
async fn the_late_messages_beyond_those_the_inbox_lists_count_too(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    for n in 0..201 {
        let from = format!("guest{n}@elsewhere.test");
        desk.receives(&from, "2026-03-03T09:00:00Z").await;
    }
    desk.at("2026-03-03T10:00:01Z");
    assert_eq!(count(&desk.admin().await).await, [200, 0, 200]);
    let sla = desk.sla("period=7d").await;
    assert_eq!(sorted_in_time(&sla), "0/201, 0/0");
    assert_eq!(still_waiting(&sla)[0], Some(201));
}

/// The limit counts in the coverage of the default SLA as the message is sorted. While it cannot be
/// counted, for a time zone the core does not know or a coverage without hours, messages are sorted all
/// the same, and count nowhere.
#[sqlx::test]
async fn a_limit_that_cannot_be_counted_keeps_no_message_in_the_inbox(db: PgPool) {
    let desk = Desk::new(db).await;
    let admin = desk.admin().await;
    make(&admin, "Standard", office_hours()).await;
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let period = "from=2026-03-01&to=2026-03-31";
    // Half an hour on Friday evening and half on Monday morning.
    let over_a_weekend = ["2026-03-06T16:30:00Z", "2026-03-09T08:00:00Z"];
    desk.discards("one@elsewhere.test", over_a_weekend).await;
    assert_eq!(sorted_in_time(&desk.sla(period).await), "1/1, 0/0");

    let on_the_10th = ["2026-03-10T09:00:00Z", "2026-03-10T09:10:00Z"];
    desk.is_in("Europe/Atlantis").await;
    desk.discards("two@elsewhere.test", on_the_10th).await;
    desk.is_in("Europe/Rome").await;
    let mut no_hours = at_all_hours();
    no_hours["coverage"] = json!([]);
    let never = make(&desk.admin().await, "Never", no_hours).await;
    let uri = format!("/api/slas/{never}/default");
    let admin = desk.admin().await;
    let (status, answer) = admin.call("POST", &uri, None).await;
    assert!(status.is_success(), "{status} {answer}");
    desk.discards("three@elsewhere.test", on_the_10th).await;
    let inbox = admin.get("/api/inbox").await;
    assert_eq!(inbox, json!([]));
    assert_eq!(sorted_in_time(&desk.sla(period).await), "1/1, 0/0");
}

/// What a limited agent is answered is, whole, what a help desk without the other customers gives: the
/// open tickets, the deadlines missed, the tickets that changed and the messages. Another customer's id
/// finds what one that does not exist does.
#[sqlx::test]
async fn the_lists_and_the_counts_are_of_the_customers_within_the_access(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let otto = testing::requester(&desk.db, oakmont, OTTO).await;
    crate::requesters::depart(&desk.db, otto).await.unwrap();
    let query = "from=2026-03-03&to=2026-03-04";
    let works = async |customer: Uuid| {
        let ticket = desk.opens(customer, "2026-03-02T09:00:00Z").await;
        desk.gives(ticket, "urgent", "2026-03-03T10:00:00Z").await;
        let changes = [
            ("resolved", "2026-03-03T11:00:00Z"),
            ("open", "2026-03-03T12:00:00Z"),
        ];
        desk.moves(ticket, &changes).await;
        desk.at("2026-03-04T10:00:00Z");
    };
    works(desk.brightfield).await;
    let without_oakmont = desk.sla(query).await;
    // Late as its priority changed, and again since.
    assert_eq!(missed(&without_oakmont).len(), 2);
    assert_eq!(now(&without_oakmont).len(), 1);
    assert_eq!(without_oakmont["priority_changed"]["value"], 1);
    assert_eq!(without_oakmont["reopened"]["value"], 1);

    works(oakmont).await;
    desk.discards(OTTO, ["2026-03-03T09:00:00Z", "2026-03-03T09:10:00Z"])
        .await;
    let nobody = ["2026-03-03T09:00:00Z", "2026-03-03T09:10:00Z"];
    desk.discards("guest@elsewhere.test", nobody).await;
    desk.at("2026-03-04T10:00:00Z");
    assert_eq!(desk.sla_as(LENA, query).await, without_oakmont);
    let of = |customer: Uuid| format!("{query}&customer={customer}");
    let nothing = desk.sla_as(LENA, &of(Uuid::new_v4())).await;
    assert_eq!(desk.sla_as(LENA, &of(oakmont)).await, nothing);
    assert_eq!(nothing["now"]["of"], 0);

    let whole = desk.sla(query).await;
    assert_eq!((missed(&whole).len(), now(&whole).len()), (4, 2));
    assert_eq!(whole["priority_changed"]["value"], 2);
    assert_eq!(whole["reopened"]["value"], 2);
    assert_eq!(sorted_in_time(&whole), "2/2, 0/0");
    let of_oakmont = desk.sla(&of(oakmont)).await;
    assert_eq!(sorted_in_time(&of_oakmont), "1/1, 0/0");
}

/// A limited agent's figures count the messages the inbox showed them, those of a sender who departed
/// from one of their customers: also after the sender came back or the message went on a ticket of a
/// customer outside their access, which they are not told of, and not one sorted onto their customer's
/// ticket that they never saw.
#[sqlx::test]
async fn a_limited_agent_s_figures_count_the_messages_the_inbox_showed_them(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    let ada = testing::requester(&desk.db, desk.brightfield, ADA).await;
    crate::requesters::depart(&desk.db, ada).await.unwrap();
    desk.limits_the_inbox(json!({"amount": 1, "unit": "hours"}))
        .await;
    let theirs = desk.opens(oakmont, "2026-03-03T08:00:00Z").await;
    let to_ticket = |number: i64| json!({"ticket_number": number});
    let instants = ["2026-03-03T09:00:00Z", "2026-03-03T09:10:00Z"];
    desk.sorts(ADA, instants, "attach", to_ticket(theirs)).await;
    desk.discards(ADA, ["2026-03-03T09:00:00Z", "2026-03-03T11:00:00Z"])
        .await;
    let ours = desk.opens(desk.brightfield, "2026-03-03T08:00:00Z").await;
    let guest = "guest@elsewhere.test";
    desk.sorts(guest, instants, "attach", to_ticket(ours)).await;
    desk.at("2026-03-03T12:00:00Z");

    let of = |customer: Uuid| format!("period=7d&customer={customer}");
    let of_brightfield = of(desk.brightfield);
    let lena = async |query: &str| sorted_in_time(&desk.sla_as(LENA, query).await);
    assert_eq!(lena("period=7d").await, "1/2, 0/0");
    assert_eq!(lena(&of_brightfield).await, "1/2, 0/0");
    assert_eq!(lena(&of(oakmont)).await, "0/0, 0/0");
    // For who reads both tickets, each message is of the customer of the ticket it is on.
    assert_eq!(sorted_in_time(&desk.sla("period=7d").await), "2/3, 0/0");
    assert_eq!(sorted_in_time(&desk.sla(&of_brightfield).await), "1/2, 0/0");
    assert_eq!(sorted_in_time(&desk.sla(&of(oakmont)).await), "1/1, 0/0");

    crate::requesters::bring_back(&desk.db, ada).await.unwrap();
    assert_eq!(lena("period=7d").await, "1/2, 0/0");
}
