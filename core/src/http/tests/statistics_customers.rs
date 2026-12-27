//! The Customers and assets tab of the statistics (docs/domain-rules.md, "Statistics"): who and what
//! takes the work, on small sets where the answer is counted by hand, for the customers of each agent's
//! customer access.
//!
//! The help desk is in Rome, two hours ahead of UTC from 29 March 2026. Where it has an SLA, that one
//! counts at all hours, and gives a normal ticket 4 hours for the first response and 24 for the solution.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::statistics_sla;
use super::ticket_origin::opened;
use super::{ADA, Client, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::testing;

const CUSTOMERS: &str = "/api/statistics/customers";
const ADMIN: &str = "marco@northgate.test";
const LENA: &str = "lena@northgate.test";
const OTTO: &str = "otto@oakmont.test";
const DONE: StatusCode = StatusCode::NO_CONTENT;
const CREATED: StatusCode = StatusCode::CREATED;
const APRIL: &str = "from=2026-04-01&to=2026-04-30";
const HOUR: i64 = 60 * 60;

impl Desk {
    async fn customers(&self, query: &str) -> Value {
        self.customers_as(ADMIN, query).await
    }

    async fn customers_as(&self, email: &str, query: &str) -> Value {
        let agent = self.signed_in(email).await;
        agent.get(&format!("{CUSTOMERS}?{query}")).await
    }

    /// The number of a ticket opened by hand at `instant` with what `more` says of it.
    async fn opens_with(&self, customer: Uuid, instant: &str, more: Value) -> i64 {
        self.at(instant);
        let mut body = json!({"customer_id": customer, "title": "Printer"});
        let more = more.as_object().unwrap().clone();
        body.as_object_mut().unwrap().extend(more);
        opened(&self.admin().await, "/api/tickets", body).await
    }

    async fn posts(&self, uri: &str, body: Value) {
        self.admin().await.does("POST", uri, body, DONE).await;
    }
}

/// The rows of the list `of`, each as the names of `fields` say it.
fn rows(answer: &Value, of: &str, fields: &[&str]) -> Vec<Value> {
    let list = answer.pointer(of).and_then(Value::as_array).unwrap();
    list.iter()
        .map(|row| fields.iter().map(|field| row[field].clone()).collect())
        .collect()
}

/// Each customer's name with its tickets opened, resolved and open now.
fn counts(answer: &Value) -> Vec<Value> {
    let fields = ["name", "opened", "resolved", "open_now"];
    rows(answer, "/by_customer", &fields)
}

/// Each requester's address, or each asset's name, with their tickets.
fn most(answer: &Value, of: &str) -> Vec<Value> {
    match of {
        "requesters" => rows(answer, "/requesters/requesters", &["address", "tickets"]),
        _ => rows(answer, "/assets/assets", &["name", "tickets"]),
    }
}

/// Each customer with something to tell in the period has a row, the one with the most tickets opened
/// first: those opened and resolved in it, those open now, the median time to the solution, over how
/// many, and the share of deadlines met, of both kinds, against its own share to respect. One whose only
/// ticket was closed before has none.
#[sqlx::test]
async fn each_customer_is_told_with_its_tickets_its_time_and_its_share(db: PgPool) {
    let desk = statistics_sla::desk(db).await;
    let [oakmont, fernside, ashgrove] =
        ["Oakmont", "Fernside", "Ashgrove"].map(|name| testing::customer(&desk.db, name));
    let (oakmont, fernside, ashgrove) = (oakmont.await, fernside.await, ashgrove.await);
    let values = json!({"deadlines_to_respect_percent": 50, "at_risk_below_percent": null});
    desk.puts(
        &format!("/api/customers/{}/sla-values", desk.brightfield),
        values,
    )
    .await;
    // Open since March: missed today, as is its row.
    desk.opens(oakmont, "2026-03-10T08:00:00Z").await;
    let number = desk.opens(fernside, "2026-03-10T08:00:00Z").await;
    desk.moves(number, &[("closed", "2026-03-10T09:00:00Z")])
        .await;
    // 72 hours, its solution missed.
    let number = desk.opens(desk.brightfield, "2026-03-30T08:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-04-02T08:00:00Z")])
        .await;
    // 4 hours, both deadlines met; 6 hours, the first response missed.
    let number = desk.writes(ADA, "2026-04-03T08:00:00Z").await;
    desk.replies(number, "open", "2026-04-03T10:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-04-03T12:00:00Z")])
        .await;
    let number = desk.writes(ADA, "2026-04-04T08:00:00Z").await;
    desk.replies(number, "resolved", "2026-04-04T14:00:00Z")
        .await;
    // One that is still open, and one of a customer whose name comes first.
    desk.opens(desk.brightfield, "2026-04-19T20:00:00Z").await;
    let number = desk.opens(ashgrove, "2026-04-19T20:00:00Z").await;
    desk.moves(number, &[("closed", "2026-04-19T21:00:00Z")])
        .await;
    desk.at("2026-04-20T09:00:00Z");

    let april = desk.customers(APRIL).await;
    assert_eq!(
        counts(&april),
        [
            json!(["Brightfield", 3, 3, 1]),
            json!(["Ashgrove", 1, 0, 0]),
            json!(["Oakmont", 0, 0, 1]),
        ]
    );
    let row = |customer: usize| &april["by_customer"][customer];
    assert_eq!(row(0)["id"], json!(desk.brightfield));
    assert_eq!(row(0)["solution"]["tickets"], 3);
    assert_eq!(row(0)["solution"]["median_seconds"], 6 * HOUR);
    assert_eq!(row(0)["to_respect_percent"], 50);
    assert_eq!(
        row(0)["deadlines"],
        json!({"met": 3, "of": 5, "percent": 60, "respected": true})
    );
    assert_eq!(row(1)["solution"]["median_seconds"], Value::Null);
    let none = json!({"met": 0, "of": 0, "percent": null, "respected": null});
    assert_eq!(row(1)["deadlines"], none);
    assert_eq!(row(2)["to_respect_percent"], 90);
    assert_eq!(
        row(2)["deadlines"],
        json!({"met": 0, "of": 1, "percent": 0, "respected": false})
    );

    // What is open now is told whatever the period.
    let in_march = desk.customers("from=2026-03-12&to=2026-03-12").await;
    assert_eq!(
        counts(&in_march),
        [json!(["Brightfield", 0, 0, 1]), json!(["Oakmont", 0, 0, 1])]
    );
    assert_eq!(in_march["by_customer"][1]["deadlines"], none);
    assert_eq!(in_march["customers_with_ticket"]["value"], 0);
}

/// The tab's period is of whole days in Rome, both ends included, for every table: one of 3 April counts
/// what is opened, resolved or ended from midnight there, at 22:00 of the day before in UTC, and nothing
/// from the next midnight on. Each ticket here has a requester, an asset and a topic of its own.
#[sqlx::test]
async fn every_table_counts_the_whole_days_of_the_period_and_no_other(db: PgPool) {
    let desk = statistics_sla::desk(db).await;
    let mut old = Vec::new();
    for _ in 0..4 {
        old.push(desk.opens(desk.brightfield, "2026-03-31T22:00:00Z").await);
    }
    for (name, instant) in [
        ("before", "2026-04-02T21:59:59Z"),
        ("first", "2026-04-02T22:00:00Z"),
        ("last", "2026-04-03T21:59:59Z"),
        ("after", "2026-04-03T22:00:00Z"),
    ] {
        desk.at(instant);
        let address = format!("{name}@brightfield.test");
        testing::requester(&desk.db, desk.brightfield, &address).await;
        let asset = testing::asset(&desk.db, desk.brightfield, "Printer", name).await;
        let topic = json!({"parent_id": null, "names": {"en": name, "it": name}});
        let admin = desk.admin().await;
        let topic = admin.does("POST", "/api/topics", topic, CREATED).await;
        let more = json!({"requester_email": address, "asset_ids": [asset],
                          "topic_id": topic["id"]});
        desk.opens_with(desk.brightfield, instant, more).await;
        desk.moves(old.pop().unwrap(), &[("resolved", instant)])
            .await;
    }

    let told = desk.customers("from=2026-04-03&to=2026-04-03").await;
    // The four opened here are still open.
    assert_eq!(counts(&told), [json!(["Brightfield", 2, 2, 4])]);
    let row = &told["by_customer"][0];
    assert_eq!(row["solution"]["tickets"], 2);
    // 48 hours, and 72 less a second.
    assert_eq!(row["solution"]["median_seconds"], 60 * HOUR - 1);
    assert_eq!(
        row["deadlines"],
        json!({"met": 0, "of": 2, "percent": 0, "respected": false})
    );
    assert_eq!(told["tickets_with_asset"]["of"], 2);
    assert_eq!(told["tickets_with_asset"]["before"]["of"], 1);
    assert_eq!(
        most(&told, "requesters"),
        [
            json!(["first@brightfield.test", 1]),
            json!(["last@brightfield.test", 1])
        ]
    );
    assert_eq!(told["requesters"]["of"], 2);
    assert_eq!(
        most(&told, "assets"),
        [json!(["first", 1]), json!(["last", 1])]
    );
    assert_eq!(told["assets"]["of"], 2);
    let topics = told["by_topic"].as_array().unwrap().iter();
    let topics: Vec<_> = topics.map(|row| &row["topic"]["path"]["en"]).collect();
    assert_eq!(topics, ["first", "last"]);
}

/// A ticket reopened and resolved again is resolved once, at its last solution, and the time it was
/// resolved in between is not in its time; one reopened and still open is not resolved.
#[sqlx::test]
async fn a_ticket_resolved_twice_is_told_once(db: PgPool) {
    let desk = Desk::new(db).await;
    let twice = desk.opens(desk.brightfield, "2026-04-03T08:00:00Z").await;
    let reopened = [
        ("resolved", "2026-04-03T10:00:00Z"),
        ("open", "2026-04-03T13:00:00Z"),
    ];
    desk.moves(twice, &reopened).await;
    desk.moves(twice, &[("resolved", "2026-04-03T14:00:00Z")])
        .await;
    let open = desk.opens(desk.brightfield, "2026-04-03T08:00:00Z").await;
    desk.moves(open, &reopened).await;
    let april = desk.customers(APRIL).await;
    assert_eq!(counts(&april), [json!(["Brightfield", 2, 1, 1])]);
    let solution = &april["by_customer"][0]["solution"];
    assert_eq!(solution["tickets"], 1);
    assert_eq!(solution["median_seconds"], 3 * HOUR);
}

/// The time to the solution is in the hours of the SLA, from 8:30 to 18:00 in Rome, or by the clock when
/// that is asked for: from 17:00 on a Thursday to 10:30 the next day. Whether a deadline was met is the
/// same in both.
#[sqlx::test]
async fn the_time_to_the_solution_is_in_the_hours_asked_for(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin().await, "Standard", office_hours()).await;
    let number = desk.opens(desk.brightfield, "2026-04-02T15:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-04-03T08:30:00Z")])
        .await;
    let night = 17 * HOUR + HOUR / 2;
    for (hours, counted, seconds) in [
        ("", "sla", 3 * HOUR),
        ("&hours=sla", "sla", 3 * HOUR),
        ("&hours=clock", "clock", night),
    ] {
        let told = desk.customers(&format!("{APRIL}{hours}")).await;
        assert_eq!(told["hours"]["counted"], counted, "{hours}");
        let row = &told["by_customer"][0];
        assert_eq!(row["solution"]["median_seconds"], seconds, "{hours}");
        assert_eq!(row["deadlines"]["met"], 1, "{hours}");
        assert_eq!(row["deadlines"]["of"], 1, "{hours}");
    }
}

/// The customers with a ticket opened in the period, and of the tickets opened how many link an asset,
/// one or several, came from the portal and were opened by add-ons, each beside the period before.
#[sqlx::test]
async fn the_tickets_opened_are_told_by_asset_portal_and_add_on(db: PgPool) {
    let desk = Desk::new(db).await;
    let ada = testing::requester(&desk.db, desk.brightfield, ADA).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let laptop = testing::asset(&desk.db, desk.brightfield, "Laptop", "PC-RECEPTION").await;
    let printer = testing::asset(&desk.db, desk.brightfield, "Printer", "PRN-1").await;
    let admin = desk.admin().await;
    let scopes = [TICKETS_READ, TICKETS_WRITE];
    let watchtower = addon(&desk.db, &admin, "watchtower", &scopes)
        .await
        .in_state(desk.state.clone());
    let topic = json!({"names": {"en": "Hardware", "it": "Hardware"}});
    let topic = admin.does("POST", "/api/topics", topic, CREATED).await;
    let in_the_portal = async |instant: &str| {
        desk.at(instant);
        let now = desk.state.clock.now();
        let token = crate::portal::open_session(&desk.db, ada, ADA, now)
            .await
            .unwrap();
        let cookie = format!("{}={token}", crate::portal::SESSION_COOKIE);
        let ada = Client::with_cookie(desk.state.clone(), &cookie);
        let body = json!({"title": "Scanner offline", "message": "Since noon.",
                          "topic_id": topic["id"]});
        opened(&ada, "/api/portal/tickets", body).await
    };
    // The day before: a ticket from the portal, then linked to the laptop.
    let number = in_the_portal("2026-04-02T10:00:00Z").await;
    desk.puts(
        &format!("/api/tickets/{number}/assets/{laptop}"),
        Value::Null,
    )
    .await;

    let day = "2026-04-03T10:00:00Z";
    let on_both = json!({"asset_ids": [laptop, printer]});
    desk.opens_with(desk.brightfield, day, on_both).await;
    in_the_portal(day).await;
    let body = json!({"customer_id": oakmont, "title": "Disk full"});
    opened(&watchtower, "/api/addon/tickets", body).await;

    let part = |tickets: i64, of: i64, percent: Option<i64>| json!({"tickets": tickets, "of": of, "percent": percent});
    let beside = |mut now: Value, before: Value| {
        now["before"] = before;
        now
    };
    let answer = desk.customers("from=2026-04-03&to=2026-04-03").await;
    assert_eq!(
        answer["customers_with_ticket"],
        json!({"value": 2, "before": 1, "change_percent": 100})
    );
    let (none, one) = (part(0, 1, Some(0)), part(1, 1, Some(100)));
    let third = part(1, 3, Some(33));
    assert_eq!(
        answer["tickets_with_asset"],
        beside(third.clone(), one.clone())
    );
    assert_eq!(answer["tickets_from_portal"], beside(third.clone(), one));
    assert_eq!(answer["tickets_from_addons"], beside(third, none));
    let empty = desk.customers("from=2026-04-10&to=2026-04-10").await;
    let nothing = part(0, 0, None);
    assert_eq!(
        empty["tickets_with_asset"],
        beside(nothing.clone(), nothing)
    );
}

/// A ticket opened in the period counts under its topic and under each above it, also under a retired
/// one; those without a topic are last. A filter on a topic leaves it and those under it, and with the
/// other filters each table tells the tickets that have it all.
#[sqlx::test]
async fn the_tickets_opened_are_told_by_topic(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    let printer = testing::asset(&desk.db, desk.brightfield, "Printer", "PRN-1").await;
    desk.at("2026-04-02T10:00:00Z");
    let admin = desk.admin().await;
    let topic = async |parent: Option<&str>, name: &str| {
        let body = json!({"parent_id": parent, "names": {"en": name, "it": name}});
        let topic = admin.does("POST", "/api/topics", body, CREATED).await;
        topic["id"].as_str().unwrap().to_owned()
    };
    let hardware = topic(None, "Hardware").await;
    let printers = topic(Some(&hardware), "Printers").await;
    let account = topic(None, "Account").await;
    topic(None, "Unused").await;
    let opens = async |topic: Option<&str>, instant: &str| {
        let more = json!({"topic_id": topic, "requester_email": ADA, "asset_ids": [printer]});
        desk.opens_with(desk.brightfield, instant, more).await
    };
    opens(Some(&account), "2026-03-20T10:00:00Z").await;
    for topic in [
        Some(&hardware),
        Some(&printers),
        Some(&printers),
        Some(&account),
        None,
    ] {
        opens(topic.map(String::as_str), "2026-04-03T10:00:00Z").await;
    }
    let low = opens(None, "2026-04-03T10:00:00Z").await;
    desk.gives(low, "low", "2026-04-03T10:00:00Z").await;
    desk.posts(&format!("/api/topics/{printers}/retire"), Value::Null)
        .await;

    let topics = |answer: &Value| {
        let rows = answer["by_topic"].as_array().unwrap().iter();
        rows.map(|row| {
            let path = row["topic"]["path"]["en"].as_str().unwrap_or("none");
            format!("{path}: {}", row["tickets"])
        })
        .collect::<Vec<_>>()
    };
    let april = desk.customers(APRIL).await;
    assert_eq!(
        topics(&april),
        [
            "Hardware: 3",
            "Hardware › Printers: 2",
            "Account: 1",
            "none: 2"
        ]
    );
    let retired = april["by_topic"][1]["topic"]["retired_at"].is_string();
    assert!(retired, "{april}");

    let on_printers = ["Hardware › Printers: 2"].as_slice();
    for (filter, tickets, told) in [
        (format!("topic={printers}"), 2, on_printers),
        ("priority=low".to_owned(), 1, &["none: 1"]),
        ("origin=portal".to_owned(), 0, &[]),
    ] {
        let answer = desk.customers(&format!("{APRIL}&{filter}")).await;
        assert_eq!(topics(&answer), told, "{filter}");
        assert_eq!(answer["tickets_with_asset"]["of"], tickets, "{filter}");
        let listed = i64::from(tickets > 0);
        assert_eq!(answer["customers_with_ticket"]["value"], listed, "{filter}");
        assert_eq!(answer["requesters"]["of"], listed, "{filter}");
        assert_eq!(answer["assets"]["of"], listed, "{filter}");
        // Those open now too: every ticket here still is.
        let open: i64 = rows(&answer, "/by_customer", &["open_now"])
            .iter()
            .map(|row| row[0].as_i64().unwrap())
            .sum();
        assert_eq!(open, tickets, "{filter}");
    }
}

/// The requesters and the assets with the most tickets opened in the period come first, those with as
/// many by name, each with its customer. A ticket with several assets counts for each; one without a
/// requester for nobody. Who departed and what was retired stay, and say so; the tickets of a requester
/// merged into another are the other's, and those of one moved to another customer are there, without
/// the assets they had.
#[sqlx::test]
async fn the_requesters_and_the_assets_with_the_most_tickets_come_first(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let mut people = Vec::new();
    for name in ["ada", "bo", "cy", "di"] {
        let address = format!("{name}@brightfield.test");
        people.push(testing::requester(&desk.db, desk.brightfield, &address).await);
    }
    let [ada, bo, cy, di] = people[..] else {
        unreachable!()
    };
    let laptop = testing::asset(&desk.db, desk.brightfield, "Laptop", "pc-7").await;
    let printer = testing::asset(&desk.db, desk.brightfield, "Printer", "PRN-1").await;
    let switch = testing::asset(&desk.db, desk.brightfield, "Switch", "SW-1").await;
    let opens = async |requester: Option<&str>, assets: &[Uuid]| {
        let address = requester.map(|name| format!("{name}@brightfield.test"));
        let more = json!({"requester_email": address, "asset_ids": assets});
        let day = "2026-04-03T10:00:00Z";
        desk.opens_with(desk.brightfield, day, more).await
    };
    opens(Some("bo"), &[printer, laptop]).await;
    opens(Some("bo"), &[printer]).await;
    opens(Some("ada"), &[laptop]).await;
    opens(Some("cy"), &[]).await;
    opens(Some("di"), &[switch]).await;
    opens(None, &[switch, printer]).await;
    let told = desk.customers(APRIL).await;
    assert_eq!(
        most(&told, "requesters"),
        [
            json!(["bo@brightfield.test", 2]),
            json!(["ada@brightfield.test", 1]),
            json!(["cy@brightfield.test", 1]),
            json!(["di@brightfield.test", 1]),
        ]
    );
    assert_eq!(told["requesters"]["of"], 4);
    assert_eq!(
        rows(
            &told,
            "/assets/assets",
            &["name", "kind", "customer_name", "retired", "tickets"]
        ),
        [
            json!(["PRN-1", "Printer", "Brightfield", false, 3]),
            json!(["pc-7", "Laptop", "Brightfield", false, 2]),
            json!(["SW-1", "Switch", "Brightfield", false, 2]),
        ]
    );
    assert_eq!(told["assets"]["of"], 3);

    desk.posts(
        &format!("/api/requesters/{ada}/merge"),
        json!({"requester_id": cy}),
    )
    .await;
    desk.posts(&format!("/api/requesters/{bo}/depart"), Value::Null)
        .await;
    desk.posts(&format!("/api/assets/{laptop}/retire"), Value::Null)
        .await;
    let admin = desk.admin().await;
    let to = json!({"customer_id": oakmont});
    let uri = format!("/api/requesters/{di}/move");
    let (status, answer) = admin.call("POST", &uri, Some(to)).await;
    assert!(status.is_success(), "{answer}");
    let told = desk.customers(APRIL).await;
    let fields = ["address", "customer_name", "departed", "tickets"];
    assert_eq!(
        rows(&told, "/requesters/requesters", &fields),
        [
            json!(["ada@brightfield.test", "Brightfield", false, 2]),
            json!(["bo@brightfield.test", "Brightfield", true, 2]),
            json!(["di@brightfield.test", "Oakmont", false, 1]),
        ]
    );
    assert_eq!(
        rows(&told, "/assets/assets", &["name", "retired", "tickets"]),
        [
            json!(["PRN-1", false, 3]),
            json!(["pc-7", true, 2]),
            json!(["SW-1", false, 1]),
        ]
    );
    // Each leads to a page there is.
    for list in ["requesters", "assets"] {
        for row in rows(&told, &format!("/{list}/{list}"), &["id"]) {
            admin
                .get(&format!("/api/{list}/{}", row[0].as_str().unwrap()))
                .await;
        }
    }
}

/// The requesters and the assets are 100 at most, those with the most tickets, and the answer says how
/// many there are in all.
#[sqlx::test]
async fn a_long_list_is_cut_and_says_how_many_there_are(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::asset_kind(&desk.db, "Printer").await;
    for statement in [
        "WITH made AS (
             INSERT INTO requesters (id, customer_id, name)
             SELECT gen_random_uuid(), c.id, to_char(n, 'FM\"Ada \"000')
             FROM customers c, generate_series(1, 102) n WHERE c.name = 'Brightfield'
             RETURNING id
         )
         INSERT INTO requester_addresses (requester_id, address)
         SELECT id, 'a' || row_number() OVER () || '@brightfield.test' FROM made",
        "INSERT INTO assets (id, customer_id, kind_id, name)
         SELECT gen_random_uuid(), r.customer_id, k.id, r.name
         FROM requesters r, asset_kinds k WHERE k.name = 'Printer'",
        // One each, but for the last by name, who has two.
        "INSERT INTO tickets (id, customer_id, requester_id, title, origin, created_at)
         SELECT gen_random_uuid(), r.customer_id, r.id, 'Jams', 'agent', '2026-04-03T10:00:00Z'
         FROM requesters r, generate_series(1, 2) n WHERE n = 1 OR r.name = 'Ada 102'",
        "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
         SELECT t.id, t.customer_id, a.id FROM tickets t JOIN requesters r ON r.id = t.requester_id
         JOIN assets a ON a.name = r.name",
    ] {
        sqlx::query(statement).execute(&desk.db).await.unwrap();
    }
    let told = desk.customers(APRIL).await;
    for list in ["requesters", "assets"] {
        let listed = rows(&told, &format!("/{list}/{list}"), &["name", "tickets"]);
        assert_eq!(told[list]["of"], 102, "{list}");
        assert_eq!(listed.len(), 100, "{list}");
        assert_eq!(
            (&listed[0], &listed[1], &listed[99]),
            (
                &json!(["Ada 102", 2]),
                &json!(["Ada 001", 1]),
                &json!(["Ada 099", 1])
            ),
            "{list}"
        );
    }
}

/// The solutions of tickets opened before the core kept changes of state count as resolved, and in no
/// time: the answer says how many. Without an SLA the times are the clock's, and there is no share.
#[sqlx::test]
async fn the_solutions_without_a_time_are_counted_apart(db: PgPool) {
    let desk = Desk::new(db).await;
    let old = desk.opens(desk.brightfield, "2026-03-20T08:00:00Z").await;
    let new = desk.opens(desk.brightfield, "2026-04-02T08:00:00Z").await;
    desk.keeps_changes_of_state_since("2026-03-28T08:00:00Z")
        .await;
    for number in [old, new] {
        desk.moves(number, &[("resolved", "2026-04-04T08:00:00Z")])
            .await;
    }
    let april = desk.customers(APRIL).await;
    assert_eq!(counts(&april), [json!(["Brightfield", 1, 2, 0])]);
    let row = &april["by_customer"][0];
    assert_eq!(row["solution"]["tickets"], 1);
    assert_eq!(row["solution"]["median_seconds"], 48 * HOUR);
    assert_eq!(row["deadlines"]["percent"], Value::Null);
    assert_eq!(
        april["solutions_left_out"],
        json!({"before_history": 1, "without_hours": 0})
    );
    assert_eq!(april["hours"]["counted"], "clock");
    assert_eq!(april["complete_from"], "2026-03-29");
    // The tickets opened are all known, so they are compared all the same.
    assert_eq!(april["customers_with_ticket"]["before"], 1);
}

/// The answer to an agent limited to Brightfield is, whole, the one a help desk without Oakmont gives:
/// no figure counts what is Oakmont's, and no table names it. Oakmont's id finds what one that does not
/// exist does. A ticket moved there is gone from every figure with its requester and its asset.
#[sqlx::test]
async fn the_figures_and_the_tables_are_of_the_customers_within_the_access(db: PgPool) {
    let desk = statistics_sla::desk(db).await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    let topic = json!({"parent_id": null, "names": {"en": "Hardware", "it": "Hardware"}});
    desk.at("2026-04-02T08:00:00Z");
    let admin = desk.admin().await;
    let topic = admin.does("POST", "/api/topics", topic, CREATED).await;
    let works = async |customer: Uuid, address: &str, asset: &str| {
        testing::requester(&desk.db, customer, address).await;
        let asset = testing::asset(&desk.db, customer, "Printer", asset).await;
        let more = json!({"requester_email": address, "asset_ids": [asset],
                          "topic_id": topic["id"]});
        let number = desk
            .opens_with(customer, "2026-04-03T08:00:00Z", more.clone())
            .await;
        desk.moves(number, &[("resolved", "2026-04-03T09:00:00Z")])
            .await;
        desk.opens_with(customer, "2026-04-03T10:00:00Z", more)
            .await
    };
    let bo = "bo@brightfield.test";
    let open = works(desk.brightfield, bo, "PRN-1").await;
    let without_oakmont = desk.customers(APRIL).await;
    assert_eq!(counts(&without_oakmont), [json!(["Brightfield", 2, 1, 1])]);
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    works(oakmont, OTTO, "PRN-2").await;
    let whole = desk.customers(APRIL).await;
    assert_eq!(counts(&whole).len(), 2);
    assert_eq!(most(&whole, "requesters").len(), 2);
    assert_eq!(most(&whole, "assets").len(), 2);
    assert_eq!(desk.customers_as(LENA, APRIL).await, without_oakmont);

    let of = |customer: Uuid| format!("{APRIL}&customer={customer}");
    let nothing = desk.customers_as(LENA, &of(Uuid::new_v4())).await;
    assert_eq!(nothing["customers_with_ticket"]["value"], 0);
    for list in [
        "/by_customer",
        "/by_topic",
        "/requesters/requesters",
        "/assets/assets",
    ] {
        assert_eq!(nothing.pointer(list), Some(&json!([])), "{list}");
    }
    assert_eq!(desk.customers_as(LENA, &of(oakmont)).await, nothing);
    assert_eq!(counts(&desk.customers(&of(oakmont)).await).len(), 1);

    let uri = format!("/api/tickets/{open}/customer");
    let to = json!({"customer_id": oakmont, "requester": "move"});
    desk.admin()
        .await
        .does("PUT", &uri, to, StatusCode::OK)
        .await;
    let left = desk.customers_as(LENA, APRIL).await;
    // Both tickets were Bo's, and moved with him.
    assert_eq!(
        (
            &left["by_customer"],
            &left["requesters"]["of"],
            &left["assets"]["of"]
        ),
        (&json!([]), &json!(0), &json!(0))
    );
    let there = desk.customers(&of(oakmont)).await;
    assert_eq!(counts(&there), [json!(["Oakmont", 4, 2, 2])]);
    assert_eq!(most(&there, "requesters").len(), 2);
}
