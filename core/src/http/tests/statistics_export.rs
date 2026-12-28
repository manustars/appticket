//! The tickets of the statistics as a CSV file (docs/domain-rules.md, "Statistics"; ADR 0021): what
//! each column says of a ticket, worked out by hand and as the page counts it, and how the file is
//! written. Who reads the assignee is told with the figures per agent (statistics_agents.rs).
//!
//! The help desk is in Rome, an hour ahead of UTC until 29 March 2026, two after it: 2 March is a Monday.

use std::time::Duration;

use axum::body::Body;
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::Response;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::ticket_origin::opened;
use super::{ADA, Client, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::http::exports::{Exports, Limits};
use crate::http::router;
use crate::testing;

pub(super) const EXPORT: &str = "/api/statistics/export";
const CREATED: StatusCode = StatusCode::CREATED;
const MARCH: &str = "from=2026-03-01&to=2026-03-31";
pub(super) const COLUMNS: &str = "number;title;opened_at;customer;topic;priority;origin;asset;state;\
                       first_response_at;first_response_hours;first_response_sla_hours;\
                       first_response_outcome;solution_at;solution_hours;\
                       solution_hours_without_waiting;solution_sla_hours;solution_due_at;\
                       solution_outcome;replies;reopened;priority_changed";

/// A file as the core gave it.
pub(super) struct File {
    pub(super) headers: HeaderMap,
    /// Without its byte order mark.
    pub(super) text: String,
}

impl File {
    pub(super) async fn of(agent: &Client, query: &str) -> File {
        let (status, headers, bytes) = agent.download(&format!("{EXPORT}?{query}")).await;
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(status, StatusCode::OK, "{query}: {text}");
        let text = text.strip_prefix('\u{FEFF}').expect("a byte order mark");
        File {
            headers,
            text: text.to_owned(),
        }
    }

    pub(super) fn columns(&self) -> &str {
        self.text.split("\r\n").next().unwrap()
    }

    /// The cells of a column, those of each ticket in its order.
    pub(super) fn column(&self, name: &str) -> Vec<String> {
        let mut reader = csv::ReaderBuilder::new()
            .delimiter(b';')
            .from_reader(self.text.as_bytes());
        let headers = reader.headers().unwrap().clone();
        let at = headers.iter().position(|column| column == name).unwrap();
        let rows = reader.records().map(|row| row.unwrap()[at].to_owned());
        rows.collect()
    }

    /// For each ticket the cells of `names`, one after the other.
    fn rows(&self, names: &[&str]) -> Vec<String> {
        let columns: Vec<_> = names.iter().map(|name| self.column(name)).collect();
        (0..columns[0].len())
            .map(|row| {
                let cells = columns.iter().map(|column| column[row].as_str());
                cells.collect::<Vec<_>>().join(" ")
            })
            .collect()
    }
}

impl Desk {
    async fn export(&self, query: &str) -> File {
        File::of(&self.admin().await, query).await
    }

    pub(super) async fn topic(&self, parent: Option<&str>, en: &str, it: &str) -> String {
        let body = json!({"parent_id": parent, "names": {"en": en, "it": it}});
        let admin = self.admin().await;
        let topic = admin.does("POST", "/api/topics", body, CREATED).await;
        topic["id"].as_str().unwrap().to_owned()
    }

    /// The number of a ticket opened by hand at `instant` as `body` says.
    async fn opens_as(&self, instant: &str, body: Value) -> i64 {
        self.at(instant);
        opened(&self.admin().await, "/api/tickets", body).await
    }
}

/// Written by mail at 9:00 of 2 March, a Monday, replied to at 10:30 and put in Waiting, open again at
/// 14:00, resolved at 15:15, reopened the next day at 9:00 and resolved for good at 9:30. The time
/// resolved counts for nothing: it took 6 hours and 45 minutes, 3 and a quarter of them worked on. The
/// other, opened by hand, still waits for everything. Decimals and topics are in the language asked for.
#[sqlx::test]
async fn each_ticket_has_a_row_with_what_the_page_counts_of_it(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    desk.at("2026-03-02T09:00:00Z");
    let account = desk.topic(None, "Account", "Account").await;
    let unlock = desk.topic(Some(&account), "Unlock", "Sblocco").await;
    // By kind and then by name, as the ticket lists them.
    let printer = testing::asset(&desk.db, desk.brightfield, "Printer", "A-1").await;
    let laptops = testing::asset(&desk.db, desk.brightfield, "Laptop", "PC-2").await;

    let ada_s = desk.writes(ADA, "2026-03-02T08:00:00Z").await;
    desk.replies(ada_s, "waiting", "2026-03-02T09:30:00Z").await;
    desk.moves(
        ada_s,
        &[
            ("open", "2026-03-02T13:00:00Z"),
            ("resolved", "2026-03-02T14:15:00Z"),
            ("open", "2026-03-03T08:00:00Z"),
            ("resolved", "2026-03-03T08:30:00Z"),
        ],
    )
    .await;
    let by_hand = json!({
        "customer_id": desk.brightfield, "title": "Badge \"7\"; door\nin the hall",
        "topic_id": unlock, "asset_ids": [printer, laptops],
    });
    let by_hand = desk.opens_as("2026-03-30T10:00:00Z", by_hand).await;
    desk.gives(by_hand, "urgent", "2026-03-30T11:00:00Z").await;

    for (language, first, second) in [
        (
            "",
            "1.5000;4.0000;met;2026-03-03T09:30:00+01:00;6.7500;3.2500;24.0000;\
             2026-03-04T06:15:00+01:00;met;1;yes;no",
            "Account › Unlock;urgent;agent;PC-2;open;;;;;;;;4.0000;2026-03-30T17:00:00+02:00;;0;no;yes",
        ),
        (
            "&language=it",
            "1,5000;4,0000;met;2026-03-03T09:30:00+01:00;6,7500;3,2500;24,0000;\
             2026-03-04T06:15:00+01:00;met;1;yes;no",
            "Account › Sblocco;urgent;agent;PC-2;open;;;;;;;;4,0000;2026-03-30T17:00:00+02:00;;0;no;yes",
        ),
    ] {
        let file = desk.export(&format!("{MARCH}{language}")).await;
        let expected = format!(
            "{COLUMNS}\r\n\
             {ada_s};Printer;2026-03-02T09:00:00+01:00;Brightfield;;normal;mail;;resolved;\
             2026-03-02T10:30:00+01:00;{first}\r\n\
             {by_hand};\"Badge \"\"7\"\"; door\nin the hall\";2026-03-30T12:00:00+02:00;Brightfield;{second}\r\n"
        );
        assert_eq!(file.text, expected, "{language}");
    }
}

/// The name of the file says the period, a ready-made one too, and when its times are by the clock; the
/// answer is a download that nothing keeps.
#[sqlx::test]
async fn the_file_is_a_download_named_by_its_period(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    desk.at("2026-03-10T10:00:00Z");
    for (query, name) in [
        (MARCH, "tickets_2026-03-01_2026-03-31.csv"),
        ("period=7d", "tickets_2026-03-04_2026-03-10.csv"),
        (
            "period=7d&hours=clock",
            "tickets_2026-03-04_2026-03-10_clock-hours.csv",
        ),
    ] {
        let File { headers, .. } = desk.export(query).await;
        let disposition = format!("attachment; filename=\"{name}\"");
        assert_eq!(headers[header::CONTENT_DISPOSITION], disposition, "{query}");
        assert_eq!(headers[header::CONTENT_TYPE], "text/csv; charset=utf-8");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    }
}

/// A period without tickets has a file with the names of the columns alone.
#[sqlx::test]
async fn a_period_without_tickets_has_the_columns_alone(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.opens(desk.brightfield, "2026-04-01T10:00:00Z").await;
    assert_eq!(desk.export(MARCH).await.text, format!("{COLUMNS}\r\n"));
}

/// The tickets are those opened in the period, whole days of the installation's time zone, whatever
/// happened to them after it; their times are what the Times tab says, in the hours of the SLA, which
/// leave out the night and the weekend, and by the clock.
#[sqlx::test]
async fn the_times_are_those_of_the_page(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    make(&desk.admin().await, "Standard", office_hours()).await;
    desk.writes(ADA, "2026-02-28T22:59:59Z").await;
    let number = desk.writes(ADA, "2026-03-31T15:00:00Z").await;
    desk.writes(ADA, "2026-03-31T22:00:00Z").await;
    desk.replies(number, "waiting", "2026-04-01T07:30:00Z")
        .await;
    let on = [
        ("open", "2026-04-02T07:30:00Z"),
        ("resolved", "2026-04-02T08:10:00Z"),
    ];
    desk.moves(number, &on).await;
    // Long after, as the file is not of the present alone.
    desk.at("2026-05-20T10:00:00Z");
    for (hours, first, solution, worked_on) in [
        ("sla", "2.0000", "12.1667", "2.6667"),
        ("clock", "16.5000", "41.1667", "17.1667"),
    ] {
        let file = desk.export(&format!("{MARCH}&hours={hours}")).await;
        assert_eq!(file.column("number"), [number.to_string()], "{hours}");
        let cells = [
            "first_response_hours",
            "solution_hours",
            "solution_hours_without_waiting",
        ];
        let expected = format!("{first} {solution} {worked_on}");
        assert_eq!(file.rows(&cells), [expected], "{hours}");

        let query = format!("from=2026-04-01&to=2026-04-30&hours={hours}");
        let times = desk.admin().await;
        let times = times.get(&format!("/api/statistics/times?{query}")).await;
        let in_hours = |seconds: &Value| format!("{:.4}", seconds.as_f64().unwrap() / 3600.0);
        assert_eq!(in_hours(&times["first_response"]["median_seconds"]), first);
        assert_eq!(in_hours(&times["solution"]["median_seconds"]), solution);
        let parts = &times["time_spent"]["parts"];
        assert_eq!(in_hours(&parts[0]["seconds"]), worked_on, "{hours}");
    }
}

/// The times of a ticket count in the hours of its customer's SLA, not in the default one's, and by the
/// clock for a priority its SLA counts at all hours. From Tuesday at 17:00 to Wednesday at 9:00 there are
/// an hour and a half in the default SLA's, four in Oakmont's own and sixteen by the clock.
#[sqlx::test]
async fn the_times_count_in_the_hours_of_the_ticket_s_own_sla(db: PgPool) {
    let desk = Desk::new(db).await;
    let admin = desk.admin().await;
    let mut content = office_hours();
    content["times"]["urgent"]["at_all_hours"] = json!(true);
    make(&admin, "Standard", content.clone()).await;
    content["coverage"] = json!([
        {"day": "tuesday", "opens": "08:00", "closes": "20:00"},
        {"day": "wednesday", "opens": "08:00", "closes": "20:00"},
    ]);
    let long = make(&admin, "Long", content).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let choice = json!({"choice": "named", "sla_id": long});
    desk.puts(&format!("/api/customers/{oakmont}/sla"), choice)
        .await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    let otto = "otto@oakmont.test";
    testing::requester(&desk.db, oakmont, otto).await;
    let written = "2026-03-03T16:00:00Z";
    for (from, priority) in [(ADA, "normal"), (otto, "normal"), (ADA, "urgent")] {
        let number = desk.writes(from, written).await;
        if priority != "normal" {
            desk.gives(number, priority, written).await;
        }
        desk.replies(number, "resolved", "2026-03-04T08:00:00Z")
            .await;
    }
    let file = desk.export(MARCH).await;
    let cells = ["first_response_hours", "solution_hours"];
    assert_eq!(
        file.rows(&cells),
        ["1.5000 1.5000", "4.0000 4.0000", "16.0000 16.0000"]
    );
}

/// A reply to several key requesters is one. A ticket moved is told under the customer it has now, with
/// the deadline that started again there, and one an add-on opened has no deadline and no first response.
#[sqlx::test]
async fn a_ticket_has_one_row_however_it_came_and_went(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let to_keys = desk.opens(desk.brightfield, "2026-03-04T08:00:00Z").await;
    for name in ["kim@brightfield.test", "noor@brightfield.test"] {
        let key = testing::requester(&desk.db, desk.brightfield, name).await;
        crate::key_requesters::mark(&desk.db, key, None)
            .await
            .unwrap();
    }
    desk.replies(to_keys, "open", "2026-03-04T09:00:00Z").await;
    let moved = desk.opens(desk.brightfield, "2026-03-04T10:00:00Z").await;
    desk.at("2026-03-04T11:00:00Z");
    let admin = desk.admin().await;
    let to_oakmont = json!({"customer_id": oakmont, "requester": "remove"});
    let uri = format!("/api/tickets/{moved}/customer");
    admin.does("PUT", &uri, to_oakmont, StatusCode::OK).await;
    let watchtower = addon(
        &desk.db,
        &admin,
        "watchtower",
        &[TICKETS_READ, TICKETS_WRITE],
    );
    let watchtower = watchtower.await.in_state(desk.state.clone());
    let body = json!({"customer_id": oakmont, "title": "Disk full"});
    let by_addon = opened(&watchtower, "/api/addon/tickets", body).await;
    let cells = [
        "number",
        "customer",
        "origin",
        "first_response_sla_hours",
        "solution_due_at",
        "replies",
    ];
    assert_eq!(
        desk.export(MARCH).await.rows(&cells),
        [
            format!("{to_keys} Brightfield agent  2026-03-05T09:00:00+01:00 1"),
            format!("{moved} Oakmont agent  2026-03-05T12:00:00+01:00 0"),
            format!("{by_addon} Oakmont addon   0"),
        ]
    );
}

/// Of a ticket that has moved the file says no more than the ticket itself does to an agent limited to the
/// customer it has now: a deadline it had before is told only when it was met or missed, by its due
/// instant and how it ended, and never with the time the other customer's SLA gave.
#[sqlx::test]
async fn a_ticket_that_moved_keeps_the_sla_it_had_to_itself(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let admin = desk.admin().await;
    let sla = async |name: &str, hours: i64| {
        let mut content = office_hours();
        content["times"]["normal"]["solution"] = json!({"amount": hours, "unit": "hours"});
        make(&admin, name, content).await
    };
    let (seventeen, eleven) = (sla("Seventeen", 17).await, sla("Eleven", 11).await);
    let has = async |customer: Uuid, choice: Value| {
        let uri = format!("/api/customers/{customer}/sla");
        desk.puts(&uri, choice).await;
    };
    let named = |id| json!({"choice": "named", "sla_id": id});
    let (oakmont, harbor) = (
        testing::customer(&desk.db, "Oakmont").await,
        testing::customer(&desk.db, "Harbor").await,
    );
    has(desk.brightfield, named(seventeen)).await;
    has(oakmont, json!({"choice": "none"})).await;
    has(harbor, named(eleven)).await;
    let mut numbers = Vec::new();
    for to in [oakmont, harbor] {
        // Moved in time, after its deadline, and once resolved in time.
        for (state, moves_at) in [
            ("open", "2026-03-02T11:00:00Z"),
            ("open", "2026-03-12T11:00:00Z"),
            ("resolved", "2026-03-12T12:00:00Z"),
        ] {
            let number = desk.opens(desk.brightfield, "2026-03-02T09:00:00Z").await;
            if state == "resolved" {
                desk.moves(number, &[(state, "2026-03-02T10:00:00Z")]).await;
            }
            desk.at(moves_at);
            let body = json!({"customer_id": to, "requester": "remove"});
            let uri = format!("/api/tickets/{number}/customer");
            desk.admin()
                .await
                .does("PUT", &uri, body, StatusCode::OK)
                .await;
            // The deadline of an open one ends as neither again, under the SLA it has now.
            if moves_at == "2026-03-02T11:00:00Z" {
                desk.moves(number, &[("closed", "2026-03-02T12:00:00Z")])
                    .await;
            }
            numbers.push(number);
        }
    }
    let limited = CustomerAccess::Only(vec![oakmont, harbor]);
    agent_with(&desk.db, "lena@northgate.test", &[], &limited).await;
    let lena = desk.signed_in("lena@northgate.test").await;
    let file = File::of(&lena, MARCH).await;
    assert_eq!(file.column("number").len(), numbers.len());
    let given = file.column("solution_sla_hours");
    assert_eq!(given, ["", "", "", "11.0000", "11.0000", ""]);
    let told = file.rows(&["solution_due_at", "solution_outcome"]);
    assert_eq!(told[0], " ");
    assert!(told[3].ends_with("+01:00 neither"), "{told:?}");
    for (at, outcome) in [(1, "missed"), (2, "met"), (4, ""), (5, "met")] {
        // As the ticket answers it to the same agent.
        let ticket = lena.get(&format!("/api/tickets/{}", numbers[at])).await;
        let last = ticket["deadlines"].as_array().unwrap().last().unwrap();
        let state = last["state"].as_str().unwrap();
        assert_eq!(
            state,
            if outcome.is_empty() {
                "running"
            } else {
                outcome
            }
        );
        let zone = time::macros::offset!(+1);
        let format = &time::format_description::well_known::Rfc3339;
        let due = time::OffsetDateTime::parse(last["due_at"].as_str().unwrap(), format).unwrap();
        let due = due.to_offset(zone).format(format).unwrap();
        assert_eq!(told[at], format!("{due} {outcome}"));
    }
    // The report for the customer has no due instant that the other customer's SLA gave, beside how the
    // deadline ended, nor one still to come.
    let reported = async |customer: Uuid| {
        let query = format!("{MARCH}&customer={customer}&for_customer=true");
        let cells = ["solution_sla_hours", "solution_due_at", "solution_outcome"];
        File::of(&lena, &query).await.rows(&cells)
    };
    assert_eq!(reported(oakmont).await, ["  ", "  missed", "  met"]);
    let of_harbor = [&format!("11.0000 {}", told[3]), "11.0000  ", "  met"];
    assert_eq!(reported(harbor).await, of_harbor);
}

/// Of several deadlines of a kind the file tells the last one that did not end as neither met nor
/// missed, or else the last: its time, its due instant and how it ended. One past due that has not ended
/// is missed, as on the page; one that still has time, or stopped, has no outcome yet.
#[sqlx::test]
async fn a_ticket_is_told_with_the_last_of_its_deadlines(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let opens = async |instant: &str| desk.opens(desk.brightfield, instant).await;
    // Missed, then another in its place, met.
    let changed_late = opens("2026-03-02T09:00:00Z").await;
    // In time as its priority changed: only the urgent one counts.
    let changed = opens("2026-03-02T10:00:00Z").await;
    desk.gives(changed, "urgent", "2026-03-02T11:00:00Z").await;
    desk.moves(changed, &[("resolved", "2026-03-02T15:30:00Z")])
        .await;
    desk.gives(changed_late, "urgent", "2026-03-03T10:00:00Z")
        .await;
    desk.moves(changed_late, &[("resolved", "2026-03-03T13:00:00Z")])
        .await;
    // Closed without being resolved, in time.
    let closed = opens("2026-03-05T10:00:00Z").await;
    desk.moves(closed, &[("closed", "2026-03-05T11:00:00Z")])
        .await;
    // Past due, stopped and running.
    opens("2026-03-08T09:00:00Z").await;
    let stopped = opens("2026-03-09T08:00:00Z").await;
    desk.moves(stopped, &[("waiting", "2026-03-09T09:00:00Z")])
        .await;
    opens("2026-03-09T09:30:00Z").await;
    desk.at("2026-03-09T10:00:00Z");
    let file = desk.export(MARCH).await;
    let cells = ["solution_sla_hours", "solution_due_at", "solution_outcome"];
    assert_eq!(
        file.rows(&cells),
        [
            "4.0000 2026-03-03T15:00:00+01:00 met",
            "4.0000 2026-03-02T16:00:00+01:00 missed",
            "24.0000 2026-03-06T11:00:00+01:00 neither",
            "24.0000 2026-03-09T10:00:00+01:00 missed",
            "24.0000  ",
            "24.0000 2026-03-10T10:30:00+01:00 ",
        ]
    );
    // In the report for the customer the deadline still to come, of the last one, has no instant.
    let report = desk
        .export(&format!(
            "{MARCH}&customer={}&for_customer=true",
            desk.brightfield
        ))
        .await;
    let mut told = file.rows(&cells);
    *told.last_mut().unwrap() = "24.0000  ".into();
    assert_eq!(report.rows(&cells), told);
    // The first response of a ticket opened by hand is not awaited, replied to or not.
    let of_ada =
        json!({"customer_id": desk.brightfield, "title": "VPN down", "requester_email": ADA});
    let replied = desk.opens_as("2026-03-10T09:30:00Z", of_ada).await;
    desk.replies(replied, "open", "2026-03-10T10:00:00Z").await;
    let of_mail = desk.writes(ADA, "2026-03-10T10:30:00Z").await;
    desk.at("2026-03-10T15:00:00Z");
    let file = desk.export("from=2026-03-10&to=2026-03-10").await;
    let cells = [
        "number",
        "first_response_at",
        "first_response_sla_hours",
        "first_response_outcome",
        "replies",
    ];
    assert_eq!(
        file.rows(&cells),
        [
            format!("{replied}    1"),
            format!("{of_mail}  4.0000 missed 0")
        ]
    );
}

/// The replies of a ticket resolved are those until its solution, as the page tells the tickets resolved
/// with a single one.
#[sqlx::test]
async fn a_reply_after_the_solution_is_not_counted(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let number = desk.writes(ADA, "2026-03-02T08:00:00Z").await;
    desk.replies(number, "resolved", "2026-03-02T09:00:00Z")
        .await;
    desk.replies(number, "resolved", "2026-03-02T10:00:00Z")
        .await;
    assert_eq!(desk.export(MARCH).await.column("replies"), ["1"]);
    let times = desk.admin().await;
    let times = times.get(&format!("/api/statistics/times?{MARCH}")).await;
    assert_eq!(times["single_reply"]["tickets"], 1);
}

/// A ticket opened before the core kept the changes of state has a row with no time, which the page
/// leaves out too, and with the instants there are; whether it was reopened, or its priority changed, is
/// said when it is known.
#[sqlx::test]
async fn a_ticket_from_before_the_history_has_no_times(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let before = desk.writes(ADA, "2026-03-02T08:00:00Z").await;
    let solved_before = desk.writes(ADA, "2026-03-02T08:00:00Z").await;
    testing::let_tickets_change_past_the_core(&desk.db).await;
    sqlx::query("UPDATE tickets SET state = 'resolved' WHERE number = $1")
        .bind(solved_before)
        .execute(&desk.db)
        .await
        .unwrap();
    desk.keeps_changes_of_state_since("2026-03-03T08:00:00Z")
        .await;
    desk.keeps_changes_of_priority_since("2026-03-05T08:00:00Z")
        .await;
    desk.replies(before, "resolved", "2026-03-04T08:00:00Z")
        .await;
    let between = desk.writes(ADA, "2026-03-04T08:00:00Z").await;
    let after = desk.writes(ADA, "2026-03-05T08:00:00Z").await;
    let cells = [
        "number",
        "first_response_at",
        "first_response_hours",
        "solution_at",
        "solution_hours",
        "solution_hours_without_waiting",
        "reopened",
        "priority_changed",
    ];
    let at = "2026-03-04T09:00:00+01:00";
    let rows = async || desk.export(MARCH).await.rows(&cells);
    assert_eq!(
        rows().await,
        [
            format!("{before} {at}  {at}    "),
            format!("{solved_before}       "),
            format!("{between}      no "),
            format!("{after}      no no"),
        ]
    );
    desk.moves(before, &[("open", "2026-03-06T08:00:00Z")])
        .await;
    desk.gives(before, "high", "2026-03-06T08:00:00Z").await;
    assert_eq!(rows().await[0], format!("{before} {at}     yes yes"));
}

/// Without an SLA the times are by the clock, and so the file says, with neither a time given nor an
/// outcome.
#[sqlx::test]
async fn without_an_sla_the_times_are_by_the_clock(db: PgPool) {
    let desk = Desk::new(db).await;
    let number = desk.opens(desk.brightfield, "2026-03-02T17:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-03-03T08:00:00Z")])
        .await;
    let file = desk.export(MARCH).await;
    let cells = ["solution_hours", "solution_sla_hours", "solution_outcome"];
    assert_eq!(file.rows(&cells), ["15.0000  "]);
    let disposition = file.headers[header::CONTENT_DISPOSITION].to_str().unwrap();
    assert!(disposition.ends_with("_clock-hours.csv\""), "{disposition}");
}

/// What people and other systems name is written as text where a spreadsheet would run it: the title,
/// the customer, the topic, the asset and the assignee. So too inside a text, after whatever the
/// spreadsheet may split cells on instead of the file's semicolons.
#[sqlx::test]
async fn a_cell_that_would_be_a_formula_is_text(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.at("2026-03-02T09:00:00Z");
    let admin = desk.admin().await;
    let body = json!({"on": true, "acknowledged": true});
    desk.puts("/api/figures-per-agent", body).await;
    let agent: Uuid = sqlx::query_scalar("UPDATE agents SET name = '@Marco' RETURNING id")
        .fetch_one(&desk.db)
        .await
        .unwrap();
    let customer = testing::customer(&desk.db, "+Oakmont").await;
    let asset = testing::asset(&desk.db, customer, "Printer", "-PRN-1").await;
    let topic = desk.topic(None, "=Badges", "=Badge").await;
    let titles = [
        "=1+1",
        "+39 555 0100",
        "-5",
        "@SUM(A1)",
        "5 - 3 = 2",
        "Hall,=1+1",
        "Hall; \"+1",
        "Hall\t-1\n@SUM(A1)",
    ];
    for (day, title) in titles.iter().enumerate() {
        let body = json!({"customer_id": customer, "title": title, "topic_id": topic,
                          "asset_ids": [asset]});
        let instant = format!("2026-03-0{}T10:00:00Z", day + 2);
        let number = desk.opens_as(&instant, body).await;
        let uri = format!("/api/tickets/{number}/assignee");
        desk.puts(&uri, json!({"agent_id": agent})).await;
    }
    // The one file that says the assignee.
    let file = File::of(&admin, &format!("{MARCH}&agent={agent}")).await;
    assert_eq!(
        file.column("title"),
        [
            "'=1+1",
            "'+39 555 0100",
            "'-5",
            "'@SUM(A1)",
            "5 - 3 = 2",
            "Hall,'=1+1",
            "Hall; \"'+1",
            "Hall\t'-1\n'@SUM(A1)",
        ]
    );
    let cells = ["customer", "topic", "asset", "assignee"];
    assert_eq!(file.rows(&cells)[0], "'+Oakmont '=Badges '-PRN-1 '@Marco");
}

/// Every filter of the page narrows the file as it narrows the tickets the Overview counts as opened,
/// and an agent limited to some customers has the tickets of those alone, as if there were no other: a
/// filter on another finds none.
#[sqlx::test]
async fn the_file_has_the_tickets_the_page_counts(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    desk.at("2026-03-02T09:00:00Z");
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let account = desk.topic(None, "Account", "Account").await;
    let unlock = desk.topic(Some(&account), "Unlock", "Sblocco").await;
    let ada_s = desk.writes(ADA, "2026-03-02T08:00:00Z").await;
    let of = async |customer: Uuid, topic: &str| {
        let body = json!({"customer_id": customer, "title": "VPN down", "topic_id": topic});
        desk.opens_as("2026-03-02T09:00:00Z", body).await
    };
    let badge = of(desk.brightfield, &unlock).await;
    let other = of(oakmont, &account).await;
    desk.gives(other, "high", "2026-03-02T10:00:00Z").await;
    let limited = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, "lena@northgate.test", &[], &limited).await;
    let marco = desk.admin().await;
    let lena = desk.signed_in("lena@northgate.test").await;
    for (filter, all, within) in [
        (String::new(), vec![ada_s, badge, other], vec![ada_s, badge]),
        (format!("customer={oakmont}"), vec![other], vec![]),
        (format!("customer={}", Uuid::new_v4()), vec![], vec![]),
        (format!("topic={account}"), vec![badge, other], vec![badge]),
        ("priority=high".into(), vec![other], vec![]),
        ("origin=mail".into(), vec![ada_s], vec![ada_s]),
    ] {
        for (agent, numbers) in [(&marco, all), (&lena, within)] {
            let query = format!("{MARCH}&{filter}");
            let file = File::of(agent, &query).await;
            let expected: Vec<_> = numbers.iter().map(i64::to_string).collect();
            assert_eq!(file.column("number"), expected, "{filter}");
            let overview = agent
                .get(&format!("/api/statistics/overview?{query}"))
                .await;
            assert_eq!(overview["opened"]["value"], numbers.len(), "{filter}");
        }
    }
    let file = File::of(&lena, MARCH).await;
    assert!(!file.text.contains("Oakmont"));
}

/// Requesters never see a parent ticket, whose title can name other customers. The file of the report for
/// the help desk's own organization has its row, as the page counts it, without the title, which that of
/// the agents tells; and the page says which of the deadlines missed are of one.
#[sqlx::test]
async fn the_report_for_a_customer_keeps_the_title_of_a_parent_to_itself(db: PgPool) {
    let desk = super::statistics_sla::desk(db).await;
    let own = testing::help_desk(&desk.db).await;
    let titled = async |customer: Uuid, title: &str| {
        let body = json!({"customer_id": customer, "title": title});
        desk.opens_as("2026-03-02T10:00:00Z", body).await
    };
    let parent = titled(own, "Mail is down at Brightfield").await;
    titled(own, "New badge").await;
    let child = titled(desk.brightfield, "No mail").await;
    testing::attach(&desk.db, child, parent).await.unwrap();

    desk.at("2026-03-05T10:00:00Z");
    let query = format!("{MARCH}&customer={own}");
    let titles = desk.export(&query).await.column("title");
    assert_eq!(titles, ["Mail is down at Brightfield", "New badge"]);
    let report = desk.export(&format!("{query}&for_customer=true")).await;
    assert_eq!(report.column("title"), ["", "New badge"]);
    assert!(!report.text.contains("Brightfield"));
    let of_the_child = format!("{MARCH}&customer={}&for_customer=true", desk.brightfield);
    assert_eq!(
        desk.export(&of_the_child).await.column("title"),
        ["No mail"]
    );

    let sla = desk.sla("from=2026-03-01&to=2026-03-05").await;
    let missed = sla["missed_deadlines"].as_array().unwrap().iter();
    let mut missed: Vec<_> = missed
        .map(|late| {
            (
                late["title"].as_str().unwrap(),
                late["parent"].as_bool().unwrap(),
            )
        })
        .collect();
    missed.sort_unstable();
    let expected = [
        ("Mail is down at Brightfield", true),
        ("New badge", false),
        ("No mail", false),
    ];
    assert_eq!(missed, expected);
}

/// A file larger than the core makes is refused, never cut; and so is a language it does not write.
#[sqlx::test]
async fn what_cannot_be_written_is_refused_with_a_sentence(db: PgPool) {
    let desk = Desk::new(db).await;
    sqlx::query(
        "INSERT INTO tickets (id, customer_id, title, origin, created_at)
         SELECT gen_random_uuid(), $1, repeat('VPN down ', 120000), 'agent',
                timestamptz '2026-03-02T10:00:00Z' + n * interval '1 day'
         FROM generate_series(0, 33) n",
    )
    .bind(desk.brightfield)
    .execute(&desk.db)
    .await
    .unwrap();
    let admin = desk.admin().await;
    let refused = async |query: &str| {
        let uri = format!("{EXPORT}?{query}");
        admin.call("GET", &uri, None).await
    };
    let why = "The file would be larger than 32 MB, the most the help desk makes: choose a shorter \
               period, or filter the tickets.";
    assert_eq!(
        refused("from=2026-03-01&to=2026-04-30").await,
        (StatusCode::CONFLICT, json!({"error": why}))
    );
    assert_eq!(desk.export(MARCH).await.column("number").len(), 30);
    let why = "The language must be en or it.";
    assert_eq!(
        refused("language=xx").await,
        (StatusCode::BAD_REQUEST, json!({"error": why}))
    );
}

/// A desk with a file of many pieces, whose exports take turns under these limits.
async fn desk_with(db: PgPool, limits: Limits) -> Desk {
    let mut desk = Desk::new(db).await;
    desk.state.exports = Exports::with(limits);
    sqlx::query(
        "INSERT INTO tickets (id, customer_id, title, origin, created_at)
         VALUES (gen_random_uuid(), $1, repeat('VPN down ', 100000), 'agent', '2026-03-02T10:00:00Z')",
    )
    .bind(desk.brightfield)
    .execute(&desk.db)
    .await
    .unwrap();
    desk
}

impl Desk {
    /// The answer to an export, of which nothing is read yet.
    async fn starts_an_export(&self) -> Response {
        let admin = self.admin().await;
        let request = Request::get(format!("{EXPORT}?{MARCH}"))
            .header(header::COOKIE, &admin.cookie)
            .extension(super::connection_from("192.0.2.1"))
            .body(Body::empty())
            .unwrap();
        router(self.state.clone()).oneshot(request).await.unwrap()
    }

    /// An export whose turn comes, though not at once.
    async fn exports_before_long(&self) {
        for _ in 0..500 {
            if self.starts_an_export().await.status() == StatusCode::OK {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the turn of an export never came");
    }
}

/// So many exports are made or read at once: another waits for its turn, and is told to try again when it
/// does not come. The turn of one is over when its reader goes away.
#[sqlx::test]
async fn exports_take_turns(db: PgPool) {
    let long = Duration::from_secs(600);
    let limits = Limits {
        at_once: 2,
        wait: Duration::ZERO,
        made: long,
        stalled: long,
        whole: long,
    };
    let desk = desk_with(db, limits).await;
    let (one, other) = (desk.starts_an_export().await, desk.starts_an_export().await);
    assert_eq!(
        (one.status(), other.status()),
        (StatusCode::OK, StatusCode::OK)
    );
    let uri = format!("{EXPORT}?{MARCH}");
    let (status, headers, answer) = desk
        .admin()
        .await
        .call_with_headers("GET", &uri, None)
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let why = "Other exports are being made: try again in a minute.";
    assert_eq!(answer, json!({"error": why, "code": "too_many_exports"}));
    assert_eq!(headers[header::RETRY_AFTER], "60");
    drop(other);
    desk.exports_before_long().await;
    // The one still read is whole.
    let length: usize = one.headers()[header::CONTENT_LENGTH]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(length > 900_000);
    let bytes = one.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(bytes.len(), length);
}

/// A reader who takes nothing of the file, or takes too long over it, gives the turn up to the others,
/// and what they then read ends in an error.
#[sqlx::test]
async fn a_reader_that_stalls_gives_its_turn_up(db: PgPool) {
    let (short, long) = (Duration::from_millis(20), Duration::from_secs(600));
    let limits = |stalled, whole| Limits {
        at_once: 1,
        wait: Duration::ZERO,
        made: long,
        stalled,
        whole,
    };
    let mut desk = desk_with(db, limits(short, long)).await;
    for limits in [limits(short, long), limits(long, short)] {
        desk.state.exports = Exports::with(limits);
        let stalled = desk.starts_an_export().await;
        assert_eq!(stalled.status(), StatusCode::OK);
        desk.exports_before_long().await;
        assert!(stalled.into_body().collect().await.is_err());
    }
}

/// The database gives up a query that takes too long, the agent is told so, and the turn goes to another.
#[sqlx::test]
async fn a_file_that_takes_too_long_is_given_up(db: PgPool) {
    let long = Duration::from_secs(600);
    let limits = Limits {
        at_once: 1,
        wait: Duration::ZERO,
        made: Duration::from_secs(2),
        stalled: long,
        whole: long,
    };
    let desk = desk_with(db, limits).await;
    let mut holder = desk.db.begin().await.unwrap();
    sqlx::query("LOCK TABLE ticket_deadlines IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let given_up = desk.starts_an_export().await;
    assert_eq!(given_up.status(), StatusCode::CONFLICT);
    let answer = given_up.into_body().collect().await.unwrap().to_bytes();
    let why = "The file took longer to make than the help desk waits for one: try again, with a shorter \
               period or a filter.";
    let answer: Value = serde_json::from_slice(&answer).unwrap();
    assert_eq!(answer, json!({"error": why}));
    // By the database, before the core stopped waiting for it.
    let waiting: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_stat_activity
         WHERE datname = current_database() AND wait_event_type = 'Lock'",
    )
    .fetch_one(&desk.db)
    .await
    .unwrap();
    assert_eq!(waiting, 0);
    holder.rollback().await.unwrap();
    // The limit was of that transaction alone.
    let limits: Vec<String> = sqlx::query_scalar("SHOW statement_timeout")
        .fetch_all(&desk.db)
        .await
        .unwrap();
    assert_eq!(limits, ["0"]);
    desk.exports_before_long().await;
}

/// A reader who goes away while the file is being made leaves its turn taken until the database has
/// answered, or the reads nobody waits for would add up; one who goes away while waiting for a turn
/// leaves nothing behind.
#[sqlx::test]
async fn a_turn_lasts_as_long_as_the_read(db: PgPool) {
    let long = Duration::from_secs(600);
    let limits = |wait| Limits {
        at_once: 1,
        wait,
        made: long,
        stalled: long,
        whole: long,
    };
    let mut desk = desk_with(db, limits(Duration::ZERO)).await;
    let mut holder = desk.db.begin().await.unwrap();
    sqlx::query("LOCK TABLE ticket_deadlines IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let the_read_waits = async || {
        loop {
            let waiting: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                                WHERE datname = current_database() AND wait_event_type = 'Lock')",
            )
            .fetch_one(&desk.db)
            .await
            .unwrap();
            if waiting {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::select! {
        _ = desk.starts_an_export() => panic!("nothing can be read yet"),
        () = the_read_waits() => {}
    }
    // Were it given a turn, it would wait for the lock.
    let refused = tokio::time::timeout(Duration::from_secs(10), desk.starts_an_export()).await;
    let refused = refused.expect("no turn is free").status();
    assert_eq!(refused, StatusCode::SERVICE_UNAVAILABLE);
    holder.rollback().await.unwrap();
    desk.exports_before_long().await;

    desk.state.exports = Exports::with(limits(long));
    let read = desk.starts_an_export().await;
    let waits = tokio::time::timeout(Duration::from_millis(200), desk.starts_an_export()).await;
    assert!(waits.is_err());
    drop(read);
    assert_eq!(desk.starts_an_export().await.status(), StatusCode::OK);
}
