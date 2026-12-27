//! The tickets of the statistics as a CSV file (docs/domain-rules.md, "Statistics"; ADR 0021): what
//! each column says of a ticket, worked out by hand and as the page counts it, and how the file is
//! written. Who reads the assignee is told with the figures per agent (statistics_agents.rs).
//!
//! The help desk is in Rome, an hour ahead of UTC until 29 March 2026, two after it: 2 March is a Monday.

use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::ticket_origin::opened;
use super::{ADA, Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing;

pub(super) const EXPORT: &str = "/api/statistics/export";
const CREATED: StatusCode = StatusCode::CREATED;
const MARCH: &str = "from=2026-03-01&to=2026-03-31";
const COLUMNS: &str = "number;title;opened_at;customer;topic;priority;origin;asset;state;\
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

    async fn topic(&self, parent: Option<&str>, en: &str, it: &str) -> String {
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

/// Of several deadlines of a kind the file tells the last one that did not end as neither met nor
/// missed: its time, its due instant and how it ended. One past due that has not ended is missed, as on
/// the page; one that still has time, or stopped, has no outcome yet.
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
            "  ",
            "24.0000 2026-03-09T10:00:00+01:00 missed",
            "24.0000  ",
            "24.0000 2026-03-10T10:30:00+01:00 ",
        ]
    );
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
/// the customer, the topic, the asset and the assignee.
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
    for (day, title) in ["=1+1", "+39 555 0100", "-5", "@SUM(A1)", "5 - 3 = 2"]
        .iter()
        .enumerate()
    {
        let body = json!({"customer_id": customer, "title": title, "topic_id": topic,
                          "asset_ids": [asset]});
        let instant = format!("2026-03-0{}T10:00:00Z", day + 2);
        let number = desk.opens_as(&instant, body).await;
        let uri = format!("/api/tickets/{number}/assignee");
        desk.puts(&uri, json!({"agent_id": agent})).await;
    }
    let file = File::of(&admin, MARCH).await;
    assert_eq!(
        file.column("title"),
        ["'=1+1", "'+39 555 0100", "'-5", "'@SUM(A1)", "5 - 3 = 2"]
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
