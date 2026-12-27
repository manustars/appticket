//! How long tickets take (docs/domain-rules.md, "Statistics"), on the Times tab of the statistics and
//! in the Overview's figures: on small sets where the times are counted by hand, in the hours of the
//! SLAs and by the clock, for the customers of each agent's customer access.
//!
//! The help desk is in Rome, an hour ahead of UTC until 29 March 2026, two after it: 3 March is a
//! Tuesday. Its default SLA counts from Monday to Friday, from 8:30 to 18:00 there.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::ticket_origin::opened;
use super::{ADA, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::testing;

const TIMES: &str = "/api/statistics/times";
const ADMIN: &str = "marco@northgate.test";
const LENA: &str = "lena@northgate.test";
const DONE: StatusCode = StatusCode::NO_CONTENT;
const CREATED: StatusCode = StatusCode::CREATED;
const MARCH: &str = "from=2026-03-01&to=2026-03-31";

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// A desk with Ada at Brightfield and no SLA.
async fn desk(db: PgPool) -> Desk {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    desk
}

impl Desk {
    async fn times(&self, query: &str) -> Value {
        self.times_as(ADMIN, query).await
    }

    async fn times_as(&self, email: &str, query: &str) -> Value {
        let agent = self.signed_in(email).await;
        agent.get(&format!("{TIMES}?{query}")).await
    }

    /// The ticket waits from `instant` for `reason`, until 31 March when that is agreed.
    async fn waits(&self, number: i64, reason: &str, instant: &str) {
        self.at(instant);
        let agreed = (reason == "agreed_intervention").then_some("2026-03-31");
        let body = json!({"state": "waiting", "waiting_reason": reason, "agreed_date": agreed});
        let uri = format!("/api/tickets/{number}/state");
        self.admin().await.does("PUT", &uri, body, DONE).await;
    }
}

/// The tickets a time is of, its median and what nine in ten stay within.
fn time(time: &Value) -> (i64, Option<i64>, Option<i64>) {
    (
        time["tickets"].as_i64().unwrap(),
        time["median_seconds"].as_i64(),
        time["nine_in_ten_seconds"].as_i64(),
    )
}

/// The first response's and the solution's.
fn both(told: &Value) -> [(i64, Option<i64>, Option<i64>); 2] {
    [time(&told["first_response"]), time(&told["solution"])]
}

/// Of one ticket.
fn one(seconds: i64) -> (i64, Option<i64>, Option<i64>) {
    (1, Some(seconds), Some(seconds))
}

const NONE: (i64, Option<i64>, Option<i64>) = (0, None, None);

/// The tickets left out of a time: opened before the history, and of an SLA without hours.
fn left_out(time: &Value) -> (i64, i64) {
    let of = |why: &str| time["left_out"][why].as_i64().unwrap();
    (of("before_history"), of("without_hours"))
}

/// Where the time went: worked on, waiting for the customer, for a third party, for a date agreed.
fn spent(times: &Value) -> [i64; 4] {
    let spent = &times["time_spent"];
    let parts = spent["parts"].as_array().unwrap();
    let names = parts.iter().map(|part| &part["spent"]).collect::<Vec<_>>();
    assert_eq!(
        json!(names),
        json!([
            "worked_on",
            "customer",
            "third_party",
            "agreed_intervention"
        ])
    );
    let seconds = [0, 1, 2, 3].map(|at| parts[at]["seconds"].as_i64().unwrap());
    assert_eq!(spent["whole_seconds"], seconds.iter().sum::<i64>());
    seconds
}

/// Written at 17:00, replied to at 9:30 the next day and resolved at 10:30: two hours and three in the
/// SLA's, over the night by the clock. The answer says which hours it counts, and what a day is worth.
#[sqlx::test]
async fn the_times_count_in_the_hours_of_the_sla_or_by_the_clock(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin().await, "Standard", office_hours()).await;
    let number = desk.writes(ADA, "2026-03-03T16:00:00Z").await;
    desk.replies(number, "open", "2026-03-04T08:30:00Z").await;
    desk.moves(number, &[("resolved", "2026-03-04T09:30:00Z")])
        .await;
    let night = 16 * HOUR + 30 * MINUTE;
    for (hours, counted, first, solution, day) in [
        ("", "sla", 2 * HOUR, 3 * HOUR, 9 * HOUR + 30 * MINUTE),
        (
            "&hours=sla",
            "sla",
            2 * HOUR,
            3 * HOUR,
            9 * HOUR + 30 * MINUTE,
        ),
        ("&hours=clock", "clock", night, night + HOUR, 24 * HOUR),
    ] {
        let query = format!("{MARCH}{hours}");
        for told in [desk.times(&query).await, desk.overview(&query).await] {
            assert_eq!(both(&told), [one(first), one(solution)], "{hours}");
            assert_eq!(told["hours"]["counted"], counted, "{hours}");
            assert_eq!(told["hours"]["day_seconds"], day, "{hours}");
            assert_eq!(told["hours"]["default_sla"]["name"], "Standard", "{hours}");
            let coverage = &told["hours"]["default_sla"]["content"]["coverage"];
            assert_eq!(coverage[0]["opens"], "08:30", "{hours}");
        }
    }
    for tab in ["overview", "sla", "times", "customers", "team"] {
        let uri = format!("/api/statistics/{tab}?hours=office");
        let (status, _) = desk.admin().await.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{tab}");
    }
}

/// While the help desk has no SLA the times count by the clock, and the answer says so. Once it has
/// one, they count in the default SLA's hours also for the tickets opened before, which have none.
#[sqlx::test]
async fn a_ticket_without_an_sla_counts_in_the_hours_of_the_default_one(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.opens(desk.brightfield, "2026-03-06T16:00:00Z").await;
    // From Friday at 17:00 to Monday at 9:30.
    desk.moves(number, &[("resolved", "2026-03-09T08:30:00Z")])
        .await;
    let times = desk.times(MARCH).await;
    assert_eq!(
        times["hours"],
        json!({"counted": "clock", "default_sla": null, "day_seconds": 24 * HOUR})
    );
    assert_eq!(both(&times), [NONE, one(64 * HOUR + 30 * MINUTE)]);
    make(&desk.admin().await, "Standard", office_hours()).await;
    assert_eq!(both(&desk.times(MARCH).await), [NONE, one(2 * HOUR)]);
}

/// Each ticket counts by its own SLA as it was when it took it, and a priority the SLA counts at all
/// hours by the clock, in days of 24 hours. In a coverage with no hours no time can be told, and the
/// ticket is left out, but by the clock.
#[sqlx::test]
async fn each_ticket_counts_in_the_hours_of_its_own_sla(db: PgPool) {
    let desk = desk(db).await;
    let admin = desk.admin().await;
    let default = make(&admin, "Standard", office_hours()).await;
    let mut long = office_hours();
    long["coverage"] = json!([
        {"day": "tuesday", "opens": "08:00", "closes": "20:00"},
        {"day": "wednesday", "opens": "08:00", "closes": "20:00"},
    ]);
    long["times"]["urgent"]["at_all_hours"] = json!(true);
    let long = make(&admin, "Long", long).await;
    let nothing = json!({"coverage": [], "national_holidays_closed": false, "times": {}});
    let nothing = make(&admin, "Nothing", nothing).await;
    let mut solved = Vec::new();
    for (name, sla) in [("Oakmont", &long), ("Fernside", &nothing)] {
        let customer = testing::customer(&desk.db, name).await;
        let body = json!({"choice": "named", "sla_id": sla});
        let uri = format!("/api/customers/{customer}/sla");
        admin.does("PUT", &uri, body, DONE).await;
        solved.push(customer);
    }
    let [oakmont, fernside] = solved[..] else {
        unreachable!()
    };
    // From Tuesday at 17:00 to Wednesday at 9:00.
    let solves = async |customer: Uuid, priority: Option<&str>| {
        let number = desk.opens(customer, "2026-03-03T16:00:00Z").await;
        if let Some(priority) = priority {
            desk.gives(number, priority, "2026-03-03T16:00:00Z").await;
        }
        desk.moves(number, &[("resolved", "2026-03-04T08:00:00Z")])
            .await;
    };
    solves(desk.brightfield, None).await;
    solves(oakmont, None).await;
    solves(oakmont, Some("urgent")).await;
    solves(fernside, None).await;
    // What the SLA says from here on is for the tickets opened from here on.
    let mut edited = office_hours();
    edited["coverage"] = json!([{"day": "tuesday", "opens": "08:30", "closes": "18:00"}]);
    let uri = format!("/api/slas/{default}/versions");
    admin.does("POST", &uri, edited, CREATED).await;

    let solution = async |filter: String| {
        let times = desk.times(&format!("{MARCH}&{filter}")).await;
        time(&times["solution"])
    };
    let of = |customer: Uuid, priority: &str| format!("customer={customer}&priority={priority}");
    let from = async |customer: Uuid, priority: &str| solution(of(customer, priority)).await;
    let ninety_minutes = one(HOUR + 30 * MINUTE);
    assert_eq!(from(desk.brightfield, "normal").await, ninety_minutes);
    assert_eq!(from(oakmont, "normal").await, one(4 * HOUR));
    assert_eq!(from(oakmont, "urgent").await, one(16 * HOUR));
    assert_eq!(from(fernside, "normal").await, NONE);
    assert_eq!(
        solution(of(fernside, "normal") + "&hours=clock").await,
        one(16 * HOUR)
    );
    // A day is the default SLA's whatever the customer, unless every ticket counts by the clock.
    let day = 9 * HOUR + 30 * MINUTE;
    let times = desk.times(&format!("{MARCH}&customer={oakmont}")).await;
    assert_eq!(times["hours"]["day_seconds"], day);
    assert_eq!(times["solution"]["day_seconds"], day);
    let days = [0, 2].map(|at| times["by_priority"][at]["solution"]["day_seconds"].clone());
    assert_eq!(days, [json!(24 * HOUR), json!(day)]);
    let times = desk.times(MARCH).await;
    assert_eq!(times["solution"]["tickets"], 3);
    assert_eq!(left_out(&times["solution"]), (0, 1));
    let by_the_clock = desk.times(&format!("{MARCH}&hours=clock")).await;
    assert_eq!(left_out(&by_the_clock["solution"]), (0, 0));
}

/// The time to the solution goes from the opening to the last solution, without what the ticket spent
/// resolved, and is split into what it was worked on and what it waited by each reason, also when
/// that changes while it waits. The parts make the whole, in both kinds of hours.
#[sqlx::test]
async fn the_time_to_the_solution_is_split_by_where_it_went(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin().await, "Standard", office_hours()).await;
    // At 9:00 on Tuesday in Rome.
    let number = desk.opens(desk.brightfield, "2026-03-03T08:00:00Z").await;
    desk.waits(number, "customer", "2026-03-03T09:00:00Z").await;
    desk.waits(number, "third_party", "2026-03-03T11:00:00Z")
        .await;
    desk.moves(
        number,
        &[
            ("open", "2026-03-03T14:00:00Z"),
            ("resolved", "2026-03-03T14:30:00Z"),
            ("open", "2026-03-04T08:00:00Z"),
        ],
    )
    .await;
    // From 16:00 on Wednesday to 9:30 on Thursday.
    desk.waits(number, "agreed_intervention", "2026-03-04T15:00:00Z")
        .await;
    desk.moves(
        number,
        &[
            ("resolved", "2026-03-05T08:30:00Z"),
            ("closed", "2026-03-06T08:30:00Z"),
        ],
    )
    .await;
    let worked_on = 8 * HOUR + 30 * MINUTE;
    let times = desk.times(MARCH).await;
    assert_eq!(spent(&times), [worked_on, 2 * HOUR, 3 * HOUR, 3 * HOUR]);
    assert_eq!(time(&times["solution"]), one(16 * HOUR + 30 * MINUTE));
    let percents = [51, 12, 18, 18].map(|percent| json!(percent));
    let parts = times["time_spent"]["parts"].as_array().unwrap();
    let told: Vec<_> = parts.iter().map(|part| part["percent"].clone()).collect();
    assert_eq!(told, percents);

    let times = desk.times(&format!("{MARCH}&hours=clock")).await;
    let night = 17 * HOUR + 30 * MINUTE;
    assert_eq!(spent(&times), [worked_on, 2 * HOUR, 3 * HOUR, night]);
    assert_eq!(time(&times["solution"]), one(31 * HOUR));

    // Reopened, it has no solution until the next.
    let again = desk.opens(desk.brightfield, "2026-04-07T08:00:00Z").await;
    desk.moves(
        again,
        &[
            ("resolved", "2026-04-07T09:00:00Z"),
            ("open", "2026-04-07T10:00:00Z"),
        ],
    )
    .await;
    let april = desk.times("from=2026-04-07&to=2026-04-07").await;
    assert_eq!(time(&april["solution"]), NONE);
    assert_eq!(spent(&april), [0; 4]);
    assert_eq!(april["time_spent"]["parts"][0]["percent"], Value::Null);
}

/// Each ticket's time goes where its own changes say, also when others change in between; and where the
/// time goes is told of the tickets resolved in the period, without one resolved in the period before
/// or opened before the history.
#[sqlx::test]
async fn where_the_time_went_is_of_each_ticket_of_the_period(db: PgPool) {
    let desk = desk(db).await;
    let old = desk.opens(desk.brightfield, "2026-03-09T06:00:00Z").await;
    let before = desk.opens(desk.brightfield, "2026-03-09T08:00:00Z").await;
    desk.waits(before, "customer", "2026-03-09T09:00:00Z").await;
    desk.moves(before, &[("resolved", "2026-03-09T12:00:00Z")])
        .await;
    let one = desk.opens(desk.brightfield, "2026-03-10T08:00:00Z").await;
    let other = desk.opens(desk.brightfield, "2026-03-10T08:30:00Z").await;
    desk.waits(one, "customer", "2026-03-10T09:00:00Z").await;
    desk.waits(other, "third_party", "2026-03-10T10:00:00Z")
        .await;
    desk.moves(one, &[("open", "2026-03-10T11:00:00Z")]).await;
    desk.moves(
        other,
        &[
            ("open", "2026-03-10T12:00:00Z"),
            ("resolved", "2026-03-10T12:30:00Z"),
        ],
    )
    .await;
    desk.moves(one, &[("resolved", "2026-03-10T13:00:00Z")])
        .await;
    desk.moves(old, &[("resolved", "2026-03-10T14:00:00Z")])
        .await;
    desk.keeps_changes_of_state_since("2026-03-09T07:00:00Z")
        .await;
    let times = desk.times("from=2026-03-10&to=2026-03-10").await;
    assert_eq!(times["solution"]["tickets"], 2);
    assert_eq!(left_out(&times["solution"]), (1, 0));
    assert_eq!(spent(&times), [5 * HOUR, 2 * HOUR, 2 * HOUR, 0]);
}

/// A wait of before the core asked for its reason was for the customer.
#[sqlx::test]
async fn a_wait_without_a_reason_was_for_the_customer(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.opens(desk.brightfield, "2026-03-03T08:00:00Z").await;
    testing::let_tickets_change_past_the_core(&desk.db).await;
    // As migration 0076 brought it from what was recorded for the add-ons.
    sqlx::query(
        "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state, agent_id)
         SELECT t.id, '2026-03-03T09:00:00Z', 'open', 'waiting', a.id
         FROM tickets t CROSS JOIN agents a WHERE t.number = $1",
    )
    .bind(number)
    .execute(&desk.db)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE tickets SET state = 'waiting', waiting_reason = 'customer' WHERE number = $1",
    )
    .bind(number)
    .execute(&desk.db)
    .await
    .unwrap();
    desk.moves(number, &[("resolved", "2026-03-03T12:00:00Z")])
        .await;
    assert_eq!(spent(&desk.times(MARCH).await), [HOUR, 3 * HOUR, 0, 0]);
}

/// A first response is an agent's first reply on a ticket whose requester awaits one: later ones, a
/// note, an automatic message and an announcement are none. It counts on the day it was sent.
#[sqlx::test]
async fn the_first_response_is_the_first_reply_of_an_agent(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.at("2026-03-03T08:10:00Z");
    let note = json!({"body": "Ask the site."});
    let uri = format!("/api/tickets/{number}/notes");
    let (status, json) = desk.admin().await.call("POST", &uri, Some(note)).await;
    assert!(status.is_success(), "{status} {json}");
    // An out-of-office reply that came back on the ticket.
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, automatic, from_address, to_address,
                               subject, body_text, created_at)
         SELECT gen_random_uuid(), id, 'inbound', true, $2, 'helpdesk@helpdesk.test', 'Away', 'Away',
                '2026-03-03T08:15:00Z'
         FROM tickets WHERE number = $1",
    )
    .bind(number)
    .bind(ADA)
    .execute(&desk.db)
    .await
    .unwrap();
    assert_eq!(both(&desk.times(MARCH).await), [NONE, NONE]);
    desk.replies(number, "open", "2026-03-04T08:00:00Z").await;
    desk.replies(number, "open", "2026-03-05T08:00:00Z").await;
    // Opened by hand, nobody awaits a reply.
    let by_hand = json!({"customer_id": desk.brightfield, "title": "Badge",
                         "requester_email": ADA});
    let by_hand = opened(&desk.admin().await, "/api/tickets", by_hand).await;
    desk.replies(by_hand, "open", "2026-03-05T09:00:00Z").await;
    for (day, expected) in [(3, NONE), (4, one(24 * HOUR)), (5, NONE)] {
        let query = format!("from=2026-03-0{day}&to=2026-03-0{day}");
        let times = desk.times(&query).await;
        assert_eq!(time(&times["first_response"]), expected, "{day} March");
    }
    // Nor is a later one where the first is older than the period and the one before it.
    desk.replies(number, "open", "2026-03-07T08:00:00Z").await;
    for day in ["2026-03-07", "2026-03-08"] {
        let times = desk.times(&format!("from={day}&to={day}")).await;
        let first = &times["first_response"];
        assert_eq!([time(first), time(&first["before"])], [NONE, NONE], "{day}");
    }
}

/// What an agent announces from a parent ticket is no first response, on it or on its children.
#[sqlx::test]
async fn an_announcement_is_no_first_response(db: PgPool) {
    let desk = desk(db).await;
    let help_desk = testing::help_desk(&desk.db).await;
    let sam = "sam@northgate.test";
    testing::requester(&desk.db, help_desk, sam).await;
    let kim = testing::requester(&desk.db, desk.brightfield, "kim@brightfield.test").await;
    crate::key_requesters::mark(&desk.db, kim, None)
        .await
        .unwrap();
    let parent = desk.writes(sam, "2026-03-03T08:00:00Z").await;
    let child = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    testing::attach(&desk.db, child, parent).await.unwrap();
    desk.at("2026-03-03T09:00:00Z");
    let uri = format!("/api/tickets/{parent}/announcements");
    let body = json!({"subject": "Mail is down", "body": "We are on it."});
    let admin = desk.admin().await;
    admin.does("POST", &uri, body, CREATED).await;
    assert_eq!(time(&desk.times(MARCH).await["first_response"]), NONE);
    desk.replies(parent, "open", "2026-03-03T11:00:00Z").await;
    let times = desk.times(MARCH).await;
    assert_eq!(time(&times["first_response"]), one(3 * HOUR));
}

/// The median is halfway between the two in the middle of an even number, and nine in ten took no
/// longer than the other figure. Each says how many tickets it is of, beside the period before. The
/// bands hold each ticket once, one that ends with a band in it.
#[sqlx::test]
async fn the_figures_are_told_over_the_tickets_of_the_period(db: PgPool) {
    let desk = desk(db).await;
    let solves = async |day: u32, minutes: &[u32]| {
        for minutes in minutes {
            let instant = |hour, minute| format!("2026-03-{day:02}T{hour:02}:{minute:02}:00Z");
            let number = desk.writes(ADA, &instant(8, 0)).await;
            let at = instant(8 + minutes / 60, minutes % 60);
            desk.replies(number, "resolved", &at).await;
        }
    };
    solves(3, &[10, 30]).await;
    solves(4, &[15, 16, 30, 60, 61, 240, 241, 480, 481, 485]).await;
    let times = desk.times("from=2026-03-04&to=2026-03-04").await;
    // Between 61 and 240 minutes; and 9 of the 10 took 481 or less.
    let told = (10, Some(150 * MINUTE + 30), Some(481 * MINUTE));
    assert_eq!(both(&times), [told, told]);
    for figure in ["first_response", "solution"] {
        assert_eq!(
            time(&times[figure]["before"]),
            (2, Some(20 * MINUTE), Some(30 * MINUTE)),
            "{figure}"
        );
    }
    let bands = |of: &str| {
        let bands = times[of].as_array().unwrap().iter();
        let end = |band: &Value| band["to_seconds"].as_i64().map(|end| end / MINUTE);
        bands
            .map(|band| (end(band), band["tickets"].as_i64().unwrap()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        bands("first_response_bands"),
        [
            (Some(15), 1),
            (Some(30), 2),
            (Some(60), 1),
            (Some(240), 2),
            (Some(480), 2),
            (None, 2)
        ]
    );
    assert_eq!(
        bands("solution_bands"),
        [
            (Some(60), 4),
            (Some(240), 2),
            (Some(480), 2),
            (Some(1440), 2),
            (Some(4320), 0),
            (None, 0)
        ]
    );
    // Nothing in the period, and nothing to compare with.
    let none = desk.times("from=2026-02-01&to=2026-02-02").await;
    assert_eq!(both(&none), [NONE, NONE]);
    assert_eq!(time(&none["solution"]["before"]), NONE);
}

/// Of the tickets resolved with a reply or more, those with one alone, up to the solution: a reply to
/// several key requesters is one, and one written after the solution was not needed for it.
#[sqlx::test]
async fn the_tickets_resolved_with_a_single_reply_are_counted(db: PgPool) {
    let desk = desk(db).await;
    let before = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.replies(before, "resolved", "2026-03-03T09:00:00Z")
        .await;
    let once = desk.writes(ADA, "2026-03-04T08:00:00Z").await;
    desk.replies(once, "resolved", "2026-03-04T09:00:00Z").await;
    desk.replies(once, "resolved", "2026-03-04T10:00:00Z").await;
    let twice = desk.writes(ADA, "2026-03-04T08:00:00Z").await;
    desk.replies(twice, "open", "2026-03-04T09:00:00Z").await;
    desk.replies(twice, "resolved", "2026-03-04T10:00:00Z")
        .await;
    let never = desk.writes(ADA, "2026-03-04T08:00:00Z").await;
    desk.moves(never, &[("resolved", "2026-03-04T09:00:00Z")])
        .await;
    let to_keys = desk.opens(desk.brightfield, "2026-03-04T08:00:00Z").await;
    for name in ["kim@brightfield.test", "noor@brightfield.test"] {
        let key = testing::requester(&desk.db, desk.brightfield, name).await;
        crate::key_requesters::mark(&desk.db, key, None)
            .await
            .unwrap();
    }
    desk.replies(to_keys, "resolved", "2026-03-04T09:00:00Z")
        .await;
    let times = desk.times("from=2026-03-04&to=2026-03-04").await;
    assert_eq!(
        times["single_reply"],
        json!({"tickets": 2, "of": 3, "percent": 66,
               "before": {"tickets": 1, "of": 1, "percent": 100}})
    );
}

/// The times are told by priority, every one, and by topic, where a ticket counts under its topic and
/// under those above it, retired ones too; under a filter on a topic, up to that one. Each filter
/// narrows them, on the Overview too.
#[sqlx::test]
async fn the_times_are_told_by_priority_and_by_topic(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    desk.at("2026-03-02T10:00:00Z");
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
    let solves = async |topic: Option<&str>, priority: &str, hours: u32| {
        desk.at("2026-03-03T08:00:00Z");
        let body = json!({"customer_id": desk.brightfield, "title": "Badge", "topic_id": topic});
        let number = opened(&desk.admin().await, "/api/tickets", body).await;
        desk.gives(number, priority, "2026-03-03T08:00:00Z").await;
        let at = format!("2026-03-03T{:02}:00:00Z", 8 + hours);
        desk.moves(number, &[("resolved", &at)]).await;
    };
    solves(Some(&hardware), "urgent", 1).await;
    solves(Some(&printers), "urgent", 3).await;
    solves(Some(&printers), "low", 4).await;
    solves(Some(&account), "low", 5).await;
    solves(None, "low", 6).await;
    let answered = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.replies(answered, "open", "2026-03-03T10:00:00Z").await;
    let uri = format!("/api/topics/{printers}/retire");
    let (status, json) = admin.call("POST", &uri, None).await;
    assert_eq!(status, DONE, "{json}");

    let rows = |times: &Value| {
        let rows = times["by_topic"].as_array().unwrap().iter();
        rows.map(|row| {
            let path = row["topic"]["path"]["en"].as_str().unwrap_or("none");
            (path.to_owned(), both(row))
        })
        .collect::<Vec<_>>()
    };
    let hours = |tickets, median: i64, nine: i64| (tickets, Some(median * HOUR), Some(nine * HOUR));
    let on_printers = (2, Some(3 * HOUR + 30 * MINUTE), Some(4 * HOUR));
    let row = |path: &str, first, solution| (path.to_owned(), [first, solution]);
    let times = desk.times(MARCH).await;
    assert_eq!(
        rows(&times),
        [
            row("Hardware", NONE, hours(3, 3, 4)),
            row("Hardware › Printers", NONE, on_printers),
            row("Account", NONE, one(5 * HOUR)),
            row("none", one(2 * HOUR), one(6 * HOUR)),
        ]
    );
    let by_priority = times["by_priority"].as_array().unwrap().iter();
    let by_priority: Vec<_> = by_priority
        .map(|row| (row["priority"].clone(), both(row)))
        .collect();
    assert_eq!(
        by_priority,
        [
            (json!("urgent"), [NONE, hours(2, 2, 3)]),
            (json!("high"), [NONE, NONE]),
            (json!("normal"), [one(2 * HOUR), NONE]),
            (json!("low"), [NONE, hours(3, 5, 6)]),
        ]
    );

    let of_printers = desk.times(&format!("{MARCH}&topic={printers}")).await;
    assert_eq!(
        rows(&of_printers),
        [row("Hardware › Printers", NONE, on_printers)]
    );
    for (filter, solutions) in [
        (format!("topic={hardware}"), 3),
        ("priority=low".to_owned(), 3),
        ("origin=mail".to_owned(), 0),
        ("origin=agent".to_owned(), 5),
        (format!("customer={oakmont}"), 0),
    ] {
        let query = format!("{MARCH}&{filter}");
        let times = desk.times(&query).await;
        assert_eq!(times["solution"]["tickets"], solutions, "{filter}");
        // The Overview counts the same tickets, and as resolved too.
        let overview = desk.overview(&query).await;
        assert_eq!(overview["solution"], times["solution"], "{filter}");
        assert_eq!(overview["resolved"]["value"], solutions, "{filter}");
    }
    let low = desk.times(&format!("{MARCH}&priority=low")).await;
    assert_eq!(low["by_priority"].as_array().unwrap().len(), 1);
}

/// A ticket keeps its times when it is moved or its priority changes, unlike its deadlines: they count
/// from its opening, whole, in the hours of the SLA and of the priority it has now, and under the
/// customer it is of now.
#[sqlx::test]
async fn a_move_or_another_priority_starts_no_time_again(db: PgPool) {
    let desk = desk(db).await;
    let admin = desk.admin().await;
    let mut standard = office_hours();
    standard["times"]["urgent"]["at_all_hours"] = json!(true);
    make(&admin, "Standard", standard).await;
    let mut long = office_hours();
    long["coverage"] = json!([
        {"day": "tuesday", "opens": "08:00", "closes": "20:00"},
        {"day": "wednesday", "opens": "08:00", "closes": "20:00"},
    ]);
    let long = make(&admin, "Long", long).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let uri = format!("/api/customers/{oakmont}/sla");
    let body = json!({"choice": "named", "sla_id": long});
    admin.does("PUT", &uri, body, DONE).await;

    // From Tuesday at 17:00 to Wednesday at 10:00: two hours and a half at Brightfield, five at Oakmont.
    let number = desk.opens(desk.brightfield, "2026-03-03T16:00:00Z").await;
    desk.at("2026-03-04T08:00:00Z");
    let uri = format!("/api/tickets/{number}/customer");
    let to = json!({"customer_id": oakmont, "requester": "remove"});
    let (status, json) = desk.admin().await.call("PUT", &uri, Some(to)).await;
    assert!(status.is_success(), "{status} {json}");
    desk.moves(number, &[("resolved", "2026-03-04T09:00:00Z")])
        .await;
    let of = async |customer: Uuid| {
        let times = desk.times(&format!("{MARCH}&customer={customer}")).await;
        both(&times)
    };
    assert_eq!(of(oakmont).await, [NONE, one(5 * HOUR)]);
    assert_eq!(of(desk.brightfield).await, [NONE, NONE]);

    // Urgent from Wednesday morning, it counts at all hours since Tuesday, the night included.
    let number = desk.writes(ADA, "2026-03-03T16:00:00Z").await;
    desk.gives(number, "urgent", "2026-03-04T08:00:00Z").await;
    desk.replies(number, "resolved", "2026-03-04T09:00:00Z")
        .await;
    let night = one(17 * HOUR);
    assert_eq!(of(desk.brightfield).await, [night, night]);
}

/// A ticket closed without being resolved has no solution, and nothing of it is left out. One an
/// add-on opened has one, and no first response, as nobody awaits a reply on it.
#[sqlx::test]
async fn a_ticket_closed_unresolved_has_no_solution_nor_an_add_on_s_a_first_response(db: PgPool) {
    let desk = desk(db).await;
    let closed = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.moves(closed, &[("closed", "2026-03-03T09:00:00Z")])
        .await;
    let times = desk.times(MARCH).await;
    assert_eq!(both(&times), [NONE, NONE]);
    assert_eq!(spent(&times), [0; 4]);
    for figure in ["first_response", "solution"] {
        assert_eq!(left_out(&times[figure]), (0, 0), "{figure}");
    }

    desk.at("2026-03-04T08:00:00Z");
    let kim = testing::requester(&desk.db, desk.brightfield, "kim@brightfield.test").await;
    crate::key_requesters::mark(&desk.db, kim, None)
        .await
        .unwrap();
    let watchtower = addon(
        &desk.db,
        &desk.admin().await,
        "watchtower",
        &[TICKETS_READ, TICKETS_WRITE],
    )
    .await
    .in_state(desk.state.clone());
    let body = json!({"customer_id": desk.brightfield, "title": "Disk full"});
    let watched = opened(&watchtower, "/api/addon/tickets", body).await;
    desk.replies(watched, "resolved", "2026-03-04T10:00:00Z")
        .await;
    let times = desk.times(MARCH).await;
    assert_eq!(both(&times), [NONE, one(2 * HOUR)]);
    let times = desk.times(&format!("{MARCH}&origin=addon")).await;
    assert_eq!(times["solution"]["tickets"], 1);
}

/// The times of a ticket opened before the core kept the changes of state are left out, whenever it is
/// replied to or resolved, and the figures say how many are: also in a period that is complete, and
/// for the one before it, and where no other ticket counts. Its replies are known, so that it counts
/// among those resolved with a single one.
#[sqlx::test]
async fn the_times_of_a_ticket_from_before_the_history_are_left_out(db: PgPool) {
    let desk = desk(db).await;
    let mut old = Vec::new();
    for _ in 0..3 {
        old.push(desk.writes(ADA, "2026-03-02T08:00:00Z").await);
    }
    desk.replies(old[0], "resolved", "2026-03-04T08:00:00Z")
        .await;
    let new = desk.writes(ADA, "2026-03-04T08:00:00Z").await;
    desk.replies(new, "resolved", "2026-03-04T09:00:00Z").await;
    desk.replies(old[1], "resolved", "2026-03-10T08:00:00Z")
        .await;
    desk.replies(old[2], "resolved", "2026-03-11T08:00:00Z")
        .await;
    let first = "from=2026-03-04&to=2026-03-04";
    assert_eq!(desk.times(first).await["solution"]["tickets"], 2);
    desk.keeps_changes_of_state_since("2026-03-03T07:00:00Z")
        .await;
    let times = desk.times(first).await;
    assert_eq!(both(&times), [one(HOUR), one(HOUR)]);
    assert_eq!(times["single_reply"]["of"], 2);
    assert_eq!(times["complete_from"], "2026-03-04");
    for figure in ["first_response", "solution", "single_reply"] {
        assert_eq!(times[figure]["before"], Value::Null, "{figure}");
    }
    let later = "from=2026-03-11&to=2026-03-11";
    let overview = desk.overview(later).await;
    assert_eq!(overview["resolved"]["value"], 1);
    for told in [desk.times(later).await, overview] {
        assert_eq!(told["complete_from"], Value::Null);
        assert_eq!(both(&told), [NONE, NONE]);
        for figure in ["first_response", "solution"] {
            assert_eq!(left_out(&told[figure]), (1, 0), "{figure}");
            assert_eq!(left_out(&told[figure]["before"]), (1, 0), "{figure}");
        }
    }
}

/// The answer to an agent limited to Brightfield is, whole, the one a help desk without Oakmont gives,
/// and Oakmont's id finds what one that does not exist does. The Overview's times narrow the same.
#[sqlx::test]
async fn the_times_count_only_the_customers_within_the_access(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin().await, "Standard", office_hours()).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let otto = "otto@oakmont.test";
    testing::requester(&desk.db, oakmont, otto).await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    let works = async |from: &str, hour: u32| {
        let number = desk.writes(from, "2026-03-03T08:00:00Z").await;
        let at = format!("2026-03-03T{hour:02}:00:00Z");
        desk.replies(number, "resolved", &at).await;
    };
    works(ADA, 9).await;
    let without_oakmont = desk.times(MARCH).await;
    assert_eq!(both(&without_oakmont), [one(HOUR), one(HOUR)]);
    works(otto, 15).await;
    assert_eq!(desk.times(MARCH).await["solution"]["tickets"], 2);
    assert_eq!(desk.times_as(LENA, MARCH).await, without_oakmont);
    let lena = desk.signed_in(LENA).await;
    let overview = lena.get(&format!("/api/statistics/overview?{MARCH}")).await;
    assert_eq!(both(&overview), [one(HOUR), one(HOUR)]);

    let of = |customer: Uuid| format!("{MARCH}&customer={customer}");
    let nothing = desk.times_as(LENA, &of(Uuid::new_v4())).await;
    assert_eq!(both(&nothing), [NONE, NONE]);
    assert_eq!(desk.times_as(LENA, &of(oakmont)).await, nothing);
}
