//! The SLA tab of the statistics (docs/domain-rules.md, "Statistics" and "SLAs"; ADR 0019): the
//! shares of deadlines met over a period, through it, by priority and by customer, on small sets
//! where the answer is counted by hand, for the customers of each agent's customer access.
//!
//! The help desk is in Rome, an hour ahead of UTC on these days of March 2026. Unless a test says
//! otherwise its SLA counts at all hours, and gives a normal ticket 4 hours for the first response
//! and 24 for the solution, an urgent one 1 and 4.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_messages::e_mail_by;
use super::slas::{make, office_hours};
use super::statistics::Desk;
use super::ticket_origin::opened;
use super::{ADA, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing;

pub(super) const SLA: &str = "/api/statistics/sla";
const DONE: StatusCode = StatusCode::NO_CONTENT;
const ADMIN: &str = "marco@northgate.test";

/// What the SLA of these tests says.
pub(super) fn at_all_hours() -> Value {
    let hours = |first_response: i32, solution: i32| {
        json!({
            "first_response": {"amount": first_response, "unit": "hours"},
            "solution": {"amount": solution, "unit": "hours"},
            "at_all_hours": true,
        })
    };
    let mut content = office_hours();
    content["times"] = json!({"urgent": hours(1, 4), "normal": hours(4, 24)});
    content
}

/// A desk whose default SLA, made before every ticket, is `at_all_hours`, with Ada at Brightfield.
pub(super) async fn desk(db: PgPool) -> Desk {
    let desk = Desk::new(db).await;
    gets_its_sla(&desk).await;
    desk
}

/// The desk makes its default SLA, `at_all_hours`, and has Ada at Brightfield.
pub(super) async fn gets_its_sla(desk: &Desk) {
    make(&desk.admin().await, "Standard", at_all_hours()).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
}

impl Desk {
    pub(super) async fn sla(&self, query: &str) -> Value {
        self.sla_as(ADMIN, query).await
    }

    pub(super) async fn sla_as(&self, email: &str, query: &str) -> Value {
        let agent = self.signed_in(email).await;
        agent.get(&format!("{SLA}?{query}")).await
    }

    /// The number of the ticket an e-mail of `from` opens at `instant`.
    pub(super) async fn writes(&self, from: &str, instant: &str) -> i64 {
        self.at(instant);
        e_mail_by(&self.state.clock, &self.db, from, "Ada", "Printer", None).await
    }

    /// An agent replies on the ticket at `instant`, which goes to the state `then`.
    pub(super) async fn replies(&self, number: i64, then: &str, instant: &str) {
        self.at(instant);
        let uri = format!("/api/tickets/{number}/replies");
        let closes = then == "closed";
        let reply = json!({"body": "Restart it.", "then": if closes { "open" } else { then }});
        let admin = self.admin().await;
        admin.does("POST", &uri, reply, StatusCode::ACCEPTED).await;
        if closes {
            admin.moves_as_before(number, then).await;
        }
    }

    pub(super) async fn puts(&self, uri: &str, body: Value) {
        self.admin().await.does("PUT", uri, body, DONE).await;
    }

    pub(super) async fn gives(&self, number: i64, priority: &str, instant: &str) {
        self.at(instant);
        let uri = format!("/api/tickets/{number}/priority");
        self.puts(&uri, json!({"priority": priority})).await;
    }

    /// `customer` has `percent` as its own share of deadlines to respect.
    async fn respects(&self, customer: Uuid, percent: i16) {
        let uri = format!("/api/customers/{customer}/sla-values");
        let values =
            json!({"deadlines_to_respect_percent": percent, "at_risk_below_percent": null});
        self.puts(&uri, values).await;
    }

    /// Of each day from the 1st to the 9th of March on which a deadline ended, as that day alone
    /// and as a bucket of all of them say it: `3: first 1/1, solution 0/1`.
    async fn by_day(&self) -> Vec<String> {
        let all = self.sla("from=2026-03-01&to=2026-03-09").await;
        let buckets = all["over_time"]["buckets"].as_array().unwrap();
        let mut days = Vec::new();
        for (day, bucket) in (1..=9).zip(buckets) {
            let alone = self
                .sla(&format!("from=2026-03-0{day}&to=2026-03-0{day}"))
                .await;
            assert_eq!(both(&alone), both(bucket), "{day} March");
            let shares = [("first", "first_response"), ("solution", "solution")]
                .into_iter()
                .filter(|(_, kind)| bucket[kind]["of"] != 0)
                .map(|(word, kind)| format!("{word} {}", share(&bucket[kind])))
                .collect::<Vec<_>>();
            if !shares.is_empty() {
                days.push(format!("{day}: {}", shares.join(", ")));
            }
        }
        days
    }
}

/// How many deadlines were met of those ended: `2/3`.
fn share(share: &Value) -> String {
    format!("{}/{}", share["met"], share["of"])
}

/// The shares of first response and of solution deadlines.
fn both(shares: &Value) -> [String; 2] {
    [share(&shares["first_response"]), share(&shares["solution"])]
}

/// A deadline counts on the day it ended, in Rome, up to the last instant of it, as met or as
/// missed: the first response's by the reply and the solution's by the resolution, whenever the
/// ticket was opened. The figures say how many of each kind were met of how many, the deadlines met
/// and those missed, and the same of the period before.
#[sqlx::test]
async fn a_deadline_counts_in_the_period_it_ended_in(db: PgPool) {
    let desk = desk(db).await;
    // Replied to in time on the 2nd and resolved in time on the 3rd, as that day ends in Rome.
    let kept = desk.writes(ADA, "2026-03-02T23:00:00Z").await;
    desk.replies(kept, "open", "2026-03-03T00:00:00Z").await;
    desk.moves(kept, &[("resolved", "2026-03-03T22:59:59Z")])
        .await;
    // Both late: replied to on the 3rd, and resolved as the 4th starts in Rome.
    let late = desk.writes(ADA, "2026-03-02T10:00:00Z").await;
    desk.replies(late, "open", "2026-03-03T10:00:00Z").await;
    desk.moves(late, &[("resolved", "2026-03-03T23:00:00Z")])
        .await;
    // By hand, with no first response deadline: one resolved at its due instant, one after it.
    for resolved in ["2026-03-04T10:00:00Z", "2026-03-04T10:00:01Z"] {
        let number = desk.opens(desk.brightfield, "2026-03-03T10:00:00Z").await;
        desk.moves(number, &[("resolved", resolved)]).await;
    }

    assert_eq!(
        desk.by_day().await,
        ["3: first 1/2, solution 1/1", "4: solution 1/3"]
    );
    let day = desk.sla("from=2026-03-04&to=2026-03-04").await;
    assert_eq!(
        day["solution"],
        json!({
            "met": 1, "of": 3, "percent": 33, "respected": false,
            "before": {"met": 1, "of": 1, "percent": 100, "respected": true},
        })
    );
    assert_eq!(
        day["first_response"],
        json!({
            "met": 0, "of": 0, "percent": null, "respected": null,
            "before": {"met": 1, "of": 2, "percent": 50, "respected": false},
        })
    );
    assert_eq!(
        day["met"],
        json!({"value": 1, "before": 2, "change_percent": -50})
    );
    assert_eq!(
        day["missed"],
        json!({"value": 2, "before": 1, "change_percent": 100})
    );
}

/// One past its due instant that has not ended counts as missed today, however long ago it was due,
/// and in no period that does not reach today, but for the comparison with one that does; once it
/// ends, it counts on that day. One still running, or stopped while its ticket waits, counts nowhere.
#[sqlx::test]
async fn a_deadline_past_due_and_open_counts_as_missed_today(db: PgPool) {
    let desk = desk(db).await;
    let overdue = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    let waiting = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.moves(waiting, &[("waiting", "2026-03-02T12:00:00Z")])
        .await;
    let none: [&str; 0] = [];
    desk.at("2026-03-03T10:00:00Z");
    assert_eq!(desk.by_day().await, none, "at its due instant");
    desk.at("2026-03-03T10:00:01Z");
    assert_eq!(desk.by_day().await, ["3: solution 0/1"]);

    desk.at("2026-03-06T10:00:00Z");
    assert_eq!(desk.by_day().await, ["6: solution 0/1"]);
    // Compared only with a period that starts after the help desk's first SLA, made on the 2nd.
    for (query, missed, before) in [
        ("period=7d", 1, None),
        ("from=2026-03-01&to=2026-03-05", 0, None),
        ("from=2026-03-01&to=2026-03-08", 1, None),
        ("from=2026-03-04&to=2026-03-05", 0, None),
        ("from=2026-03-05&to=2026-03-06", 1, Some(0)),
        ("from=2026-03-07&to=2026-03-08", 0, Some(1)),
    ] {
        let figure = &desk.sla(query).await["missed"];
        assert_eq!(
            (figure["value"].as_i64(), figure["before"].as_i64()),
            (Some(missed), before),
            "{query}"
        );
    }

    desk.moves(overdue, &[("resolved", "2026-03-07T10:00:00Z")])
        .await;
    desk.at("2026-03-09T10:00:00Z");
    assert_eq!(desk.by_day().await, ["7: solution 0/1"]);
}

/// A deadline that others took the place of, or that ended as its ticket was closed, counts in no
/// share unless it was missed by then, and then it counts beside the one that followed it.
#[sqlx::test]
async fn a_deadline_replaced_or_closed_counts_only_if_missed(db: PgPool) {
    let desk = desk(db).await;
    // In time as the priority changes: only the urgent's 4 hours are judged.
    let changed = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.gives(changed, "urgent", "2026-03-02T11:00:00Z").await;
    // Late by then: missed on the 3rd, and the one that follows is met on the 4th.
    let changed_late = desk.opens(desk.brightfield, "2026-03-02T09:00:00Z").await;
    desk.gives(changed_late, "urgent", "2026-03-03T10:00:00Z")
        .await;
    let closed = desk.opens(desk.brightfield, "2026-03-05T10:00:00Z").await;
    desk.moves(closed, &[("closed", "2026-03-05T11:00:00Z")])
        .await;
    let closed_late = desk.opens(desk.brightfield, "2026-03-05T10:00:00Z").await;
    desk.moves(closed_late, &[("closed", "2026-03-06T11:00:00Z")])
        .await;
    desk.moves(changed, &[("resolved", "2026-03-02T15:00:00Z")])
        .await;
    desk.moves(changed_late, &[("resolved", "2026-03-03T13:00:00Z")])
        .await;
    desk.at("2026-03-09T10:00:00Z");
    assert_eq!(
        desk.by_day().await,
        ["2: solution 1/1", "3: solution 1/2", "6: solution 0/1"]
    );
}

/// A ticket is judged at its last solution: the deadline met by one undone since counts nowhere
/// while the ticket is open, and then on the day of the last. One missed stays on its day.
#[sqlx::test]
async fn a_reopened_ticket_counts_at_its_last_solution(db: PgPool) {
    let desk = desk(db).await;
    let met = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.moves(met, &[("resolved", "2026-03-02T12:00:00Z")])
        .await;
    let missed = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.moves(missed, &[("resolved", "2026-03-04T12:00:00Z")])
        .await;
    desk.moves(met, &[("open", "2026-03-04T13:00:00Z")]).await;
    desk.moves(missed, &[("open", "2026-03-04T13:00:00Z")])
        .await;
    assert_eq!(desk.by_day().await, ["4: solution 0/1"]);
    desk.moves(met, &[("resolved", "2026-03-05T10:00:00Z")])
        .await;
    desk.moves(missed, &[("resolved", "2026-03-05T10:00:00Z")])
        .await;
    desk.at("2026-03-09T10:00:00Z");
    assert_eq!(desk.by_day().await, ["4: solution 0/1", "5: solution 1/1"]);
}

/// Through a long period the shares are told by week, the week before the first in none of them, and
/// those of a week in which no deadline ended are no share, neither none nor all.
#[sqlx::test]
async fn the_shares_are_told_by_week_and_a_week_without_deadlines_has_none(db: PgPool) {
    let desk = desk(db).await;
    // On Sunday 8 March, before the period; on Monday the 9th and on Sunday the 29th.
    for (day, hours) in [("08", 1), ("09", 1), ("09", 23), ("29", 1)] {
        let number = desk
            .opens(desk.brightfield, &format!("2026-03-{day}T00:00:00Z"))
            .await;
        let resolved = format!("2026-03-{day}T{hours:02}:00:00Z");
        desk.moves(number, &[("resolved", &resolved)]).await;
    }
    let late = desk.opens(desk.brightfield, "2026-03-08T10:00:00Z").await;
    desk.moves(late, &[("resolved", "2026-03-10T10:00:00Z")])
        .await;
    let answer = desk.sla("from=2026-03-09&to=2026-04-12").await;
    assert_eq!(answer["over_time"]["bucket_size"], "week");
    let weeks: Vec<_> = answer["over_time"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|week| (week["from"].as_str().unwrap(), week["solution"].clone()))
        .collect();
    let share = |met: i64, of: i64, percent: Option<i64>, respected: Option<bool>| json!({"met": met, "of": of, "percent": percent, "respected": respected});
    let none = || share(0, 0, None, None);
    assert_eq!(
        weeks,
        [
            ("2026-03-09", share(2, 3, Some(66), Some(false))),
            ("2026-03-16", none()),
            ("2026-03-23", share(1, 1, Some(100), Some(true))),
            ("2026-03-30", none()),
            ("2026-04-06", none()),
        ]
    );
    assert_eq!(both(&answer), ["0/0", "3/4"]);
    assert_eq!(
        answer["solution"]["before"],
        share(1, 1, Some(100), Some(true))
    );
    assert_eq!(answer["complete_from"], Value::Null);
}

/// The share to respect is the installation's over several customers and the customer's own when the
/// figures are filtered on it, as they are now; a customer without its own goes by the
/// installation's. By customer, each is judged by its own.
#[sqlx::test]
async fn the_shares_are_against_the_share_to_respect(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    desk.respects(oakmont, 50).await;
    for customer in [desk.brightfield, oakmont] {
        for resolved in ["2026-03-04T10:00:00Z", "2026-03-04T11:00:00Z"] {
            let number = desk.opens(customer, "2026-03-03T10:00:00Z").await;
            desk.moves(number, &[("resolved", resolved)]).await;
        }
    }
    let against = async |filter: &str| {
        let answer = desk
            .sla(&format!("from=2026-03-04&to=2026-03-04&{filter}"))
            .await;
        (
            answer["to_respect_percent"].clone(),
            answer["solution"]["respected"].clone(),
        )
    };
    let (of_oakmont, of_brightfield) = (
        format!("customer={oakmont}"),
        format!("customer={}", desk.brightfield),
    );
    assert_eq!(against("").await, (json!(90), json!(false)));
    assert_eq!(against(&of_brightfield).await, (json!(90), json!(false)));
    assert_eq!(against(&of_oakmont).await, (json!(50), json!(true)));
    let answer = desk.sla("from=2026-03-04&to=2026-03-04").await;
    let customers: Vec<_> = answer["by_customer"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            [
                &row["name"],
                &row["to_respect_percent"],
                &row["solution"]["respected"],
            ]
        })
        .collect();
    assert_eq!(
        customers,
        [
            [&json!("Brightfield"), &json!(90), &json!(false)],
            [&json!("Oakmont"), &json!(50), &json!(true)],
        ]
    );
    desk.respects(oakmont, 51).await;
    assert_eq!(against(&of_oakmont).await, (json!(51), json!(false)));
}

/// A share is rounded down, so that 249 met of 250 are not said to be all of them, nor to respect a
/// share of 100.
#[sqlx::test]
async fn a_share_not_reached_never_reads_as_reached(db: PgPool) {
    let desk = desk(db).await;
    desk.respects(desk.brightfield, 100).await;
    sqlx::query(
        "WITH opened AS (
             INSERT INTO tickets (id, customer_id, title, origin, created_at)
             SELECT gen_random_uuid(), $1, 'VPN down', 'agent', '2026-03-02T09:00:00Z'
             FROM generate_series(1, 250) RETURNING id
         )
         INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds, at_all_hours,
                                       due_at, ended_at, outcome)
         SELECT id, 'solution', '2026-03-02T09:00:00Z', 3600, true, '2026-03-02T10:00:00Z',
                CASE WHEN n = 1 THEN timestamptz '2026-03-02T11:00:00Z'
                     ELSE '2026-03-02T09:30:00Z' END,
                CASE WHEN n = 1 THEN 'missed' ELSE 'met' END
         FROM (SELECT id, row_number() OVER () AS n FROM opened) numbered",
    )
    .bind(desk.brightfield)
    .execute(&desk.db)
    .await
    .unwrap();
    let query = format!(
        "from=2026-03-02&to=2026-03-02&customer={}",
        desk.brightfield
    );
    let share = &desk.sla(&query).await["solution"];
    assert_eq!(
        (share["percent"].clone(), share["respected"].clone()),
        (json!(99), json!(false)),
        "{share}"
    );
}

/// By priority, the most urgent first, every priority or the one filtered on, with the deadlines of
/// the tickets that have it now, beside the times of the default SLA as it reads now. By customer,
/// those with a deadline that ended, the one with the most missed first and then by name, with the
/// name of the SLA chosen for it, also once retired.
#[sqlx::test]
async fn the_shares_are_told_by_priority_and_by_customer(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let ashdown = testing::customer(&desk.db, "Ashdown").await;
    let calder = testing::customer(&desk.db, "Calder").await;
    testing::customer(&desk.db, "Quiet").await;
    let premium = make(&desk.admin().await, "Premium", at_all_hours()).await;
    let choice = json!({"choice": "named", "sla_id": premium});
    desk.puts(&format!("/api/customers/{oakmont}/sla"), choice)
        .await;
    let uri = format!("/api/slas/{premium}/retire");
    let (status, answer) = desk.admin().await.call("POST", &uri, None).await;
    assert_eq!(status, DONE, "{answer}");

    let (in_time, late) = ("2026-03-03T10:00:00Z", "2026-03-04T10:00:00Z");
    let mut urgent = 0;
    for (customer, resolved) in [
        (desk.brightfield, in_time),
        (oakmont, in_time),
        (oakmont, late),
        (calder, in_time),
        (ashdown, in_time),
    ] {
        urgent = desk.opens(customer, "2026-03-02T10:00:00Z").await;
        desk.moves(urgent, &[("resolved", resolved)]).await;
    }
    // Resolved as a normal one, it is judged by that and counts under the priority it has now.
    desk.gives(urgent, "urgent", "2026-03-04T10:00:00Z").await;

    let query = "from=2026-03-01&to=2026-03-09";
    let answer = desk.sla(query).await;
    let priorities = |answer: &Value| {
        let rows = answer["by_priority"].as_array().unwrap().iter();
        rows.map(|row| {
            let priority = row["priority"].as_str().unwrap();
            format!("{priority} {} missed {}", both(row)[1], row["missed"])
        })
        .collect::<Vec<_>>()
    };
    assert_eq!(
        priorities(&answer),
        [
            "urgent 1/1 missed 0",
            "high 0/0 missed 0",
            "normal 3/4 missed 1",
            "low 0/0 missed 0",
        ]
    );
    let high = desk.sla(&format!("{query}&priority=high")).await;
    assert_eq!(priorities(&high), ["high 0/0 missed 0"]);
    assert_eq!(answer["default_sla"]["name"], "Standard");
    assert_eq!(
        answer["default_sla"]["times"]["urgent"],
        at_all_hours()["times"]["urgent"]
    );
    assert_eq!(
        answer["default_sla"]["times"]["low"]["solution"],
        Value::Null
    );

    let customers: Vec<_> = answer["by_customer"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            let own = row["own_sla"].as_str().unwrap_or("the default");
            let name = row["name"].as_str().unwrap();
            format!("{name}, {own}: {} missed {}", both(row)[1], row["missed"])
        })
        .collect();
    assert_eq!(
        customers,
        [
            "Oakmont, Premium: 1/2 missed 1",
            "Ashdown, the default: 1/1 missed 0",
            "Brightfield, the default: 1/1 missed 0",
            "Calder, the default: 1/1 missed 0",
        ]
    );
}

/// The deadlines of a ticket are of the customer it has now: moved late, it takes to the new one the
/// deadline it missed at the old, beside the one that started again there, both judged by the share
/// to respect of the new.
#[sqlx::test]
async fn a_moved_ticket_takes_its_deadlines_with_it(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    desk.respects(oakmont, 50).await;
    let number = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.at("2026-03-03T12:00:00Z");
    let uri = format!("/api/tickets/{number}/customer");
    let to_oakmont = json!({"customer_id": oakmont, "requester": "remove"});
    let ok = StatusCode::OK;
    desk.admin().await.does("PUT", &uri, to_oakmont, ok).await;
    desk.moves(number, &[("resolved", "2026-03-03T13:00:00Z")])
        .await;
    let answer = desk.sla("from=2026-03-03&to=2026-03-03").await;
    let customers = answer["by_customer"].as_array().unwrap();
    assert_eq!(customers.len(), 1, "{answer}");
    assert_eq!(customers[0]["name"], "Oakmont");
    assert_eq!(
        customers[0]["solution"],
        json!({"met": 1, "of": 2, "percent": 50, "respected": true})
    );
}

/// The priority, the topic and the origin each narrow every figure to the deadlines of the tickets
/// that have it, and together they all apply.
#[sqlx::test]
async fn the_shares_are_filtered_by_priority_topic_and_origin(db: PgPool) {
    let desk = desk(db).await;
    let admin = desk.admin().await;
    let body = json!({"names": {"en": "Badges", "it": "Badge"}});
    let topic = admin
        .does("POST", "/api/topics", body, StatusCode::CREATED)
        .await;
    let badges = topic["id"].as_str().unwrap();
    // By mail, both its deadlines met; by hand and on the topic, met; by hand and urgent, missed.
    let by_mail = desk.writes(ADA, "2026-03-03T08:00:00Z").await;
    desk.replies(by_mail, "resolved", "2026-03-03T09:00:00Z")
        .await;
    let body = json!({"customer_id": desk.brightfield, "title": "Badge", "topic_id": badges});
    let on_badges = opened(&desk.admin().await, "/api/tickets", body).await;
    desk.moves(on_badges, &[("resolved", "2026-03-03T10:00:00Z")])
        .await;
    let urgent = desk.opens(desk.brightfield, "2026-03-03T10:00:00Z").await;
    desk.gives(urgent, "urgent", "2026-03-03T10:00:00Z").await;
    desk.moves(urgent, &[("resolved", "2026-03-03T15:00:00Z")])
        .await;
    for (filter, first_response, solution) in [
        (String::new(), "1/1", "2/3"),
        ("priority=urgent".to_owned(), "0/0", "0/1"),
        ("priority=normal".to_owned(), "1/1", "2/2"),
        (format!("topic={badges}"), "0/0", "1/1"),
        ("origin=mail".to_owned(), "1/1", "1/1"),
        ("origin=agent".to_owned(), "0/0", "1/2"),
        (format!("origin=agent&topic={badges}"), "0/0", "1/1"),
        (format!("priority=urgent&topic={badges}"), "0/0", "0/0"),
    ] {
        let answer = desk
            .sla(&format!("from=2026-03-03&to=2026-03-03&{filter}"))
            .await;
        let expected = [first_response, solution];
        assert_eq!(both(&answer), expected, "{filter}");
        assert_eq!(
            both(&answer["over_time"]["buckets"][0]),
            expected,
            "{filter}"
        );
        match answer["by_customer"].as_array().unwrap().as_slice() {
            [] => assert_eq!(expected, ["0/0", "0/0"], "{filter}"),
            [brightfield] => assert_eq!(both(brightfield), expected, "{filter}"),
            more => panic!("{filter}: {more:?}"),
        }
    }
}

/// Without an SLA there is no default one and no deadline to count; with one, a period in which none
/// ended has the SLA and no share.
#[sqlx::test]
async fn without_an_sla_or_a_deadline_ended_there_is_no_share(db: PgPool) {
    let desk = Desk::new(db).await;
    let query = "from=2026-03-02&to=2026-03-02";
    let number = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-03-02T11:00:00Z")])
        .await;
    let empty = |answer: &Value| {
        assert_eq!(both(answer), ["0/0", "0/0"]);
        assert_eq!(answer["solution"]["percent"], Value::Null);
        assert_eq!(answer["by_customer"], json!([]));
    };
    let without = desk.sla(query).await;
    assert_eq!(without["default_sla"], Value::Null);
    empty(&without);
    make(&desk.admin().await, "Standard", office_hours()).await;
    let with = desk.sla(query).await;
    assert_eq!(with["default_sla"]["name"], "Standard");
    empty(&with);
}

/// The answer to an agent limited to Brightfield is, whole, the one a help desk without Oakmont
/// gives: met, missed and past due and open. Oakmont's id finds what one that does not exist does,
/// so that its own share to respect is not told either. An agent with no customer gets none.
#[sqlx::test]
async fn the_shares_count_only_the_customers_within_the_access(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let otto = "otto@oakmont.test";
    testing::requester(&desk.db, oakmont, otto).await;
    desk.respects(oakmont, 40).await;
    desk.respects(desk.brightfield, 80).await;
    for (email, customers) in [
        ("lena@northgate.test", vec![desk.brightfield]),
        ("nina@northgate.test", vec![]),
    ] {
        agent_with(&desk.db, email, &[], &CustomerAccess::Only(customers)).await;
    }
    let query = "from=2026-03-03&to=2026-03-04";
    let works = async |from: &str, customer: Uuid| {
        let replied = desk.writes(from, "2026-03-03T10:00:00Z").await;
        desk.replies(replied, "resolved", "2026-03-03T11:00:00Z")
            .await;
        let late = desk.opens(customer, "2026-03-02T09:00:00Z").await;
        desk.moves(late, &[("resolved", "2026-03-03T10:00:00Z")])
            .await;
        // Past due and open.
        desk.opens(customer, "2026-03-03T09:00:00Z").await;
        desk.at("2026-03-04T10:00:00Z");
    };
    works(ADA, desk.brightfield).await;
    let without_oakmont = desk.sla(query).await;
    assert_eq!(both(&without_oakmont), ["1/1", "1/3"]);
    works(otto, oakmont).await;

    assert_eq!(both(&desk.sla(query).await), ["2/2", "2/6"]);
    let lena = "lena@northgate.test";
    assert_eq!(desk.sla_as(lena, query).await, without_oakmont);
    let of = |customer: Uuid| format!("{query}&customer={customer}");
    let of_brightfield = desk.sla_as(lena, &of(desk.brightfield)).await;
    assert_eq!(both(&of_brightfield), ["1/1", "1/3"]);
    assert_eq!(of_brightfield["to_respect_percent"], 80);

    let nothing = desk.sla_as(lena, &of(Uuid::new_v4())).await;
    assert_eq!(desk.sla_as(lena, &of(oakmont)).await, nothing);
    assert_eq!(nothing["to_respect_percent"], 90);
    assert_eq!(both(&nothing), ["0/0", "0/0"]);
    let nina = desk.sla_as("nina@northgate.test", query).await;
    assert_eq!(both(&nina), ["0/0", "0/0"]);
    assert_eq!(nina["by_customer"], json!([]));
    assert_eq!(
        both(&desk.sla_as(ADMIN, &of(oakmont)).await),
        ["1/1", "1/3"]
    );
}
