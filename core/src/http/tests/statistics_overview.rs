//! The Overview of the statistics (docs/domain-rules.md, "Statistics"), beside the tickets opened and
//! resolved (`super::statistics`): the tickets open now, those at risk, how old they are and how many
//! were open through the period, and when the tickets arrive, on small sets where the answer is
//! counted by hand.
//!
//! The help desk is in Rome, an hour ahead of UTC until 29 March 2026 and from 25 October, two
//! between them.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::statistics::Desk;
use super::ticket_origin::opened;
use super::{ADA, agent_with, statistics_sla};
use crate::customer_access::CustomerAccess;
use crate::testing;

const LENA: &str = "lena@northgate.test";

/// Of each bucket of the period, the tickets that were open at its end.
fn open_at_ends(overview: &Value) -> Vec<Option<i64>> {
    let buckets = overview["over_time"]["buckets"].as_array().unwrap();
    buckets
        .iter()
        .map(|bucket| bucket["open_at_end"].as_i64())
        .collect()
}

/// A ticket is still open at the end of a day, of a week or of a month if it was open or waiting
/// then: from the day it is opened, until it is resolved or closed, and again once it is reopened.
/// The one that is not over tells how many are now, and one still to come nothing.
#[sqlx::test]
async fn the_tickets_still_open_are_told_at_the_end_of_each_bucket(db: PgPool) {
    let desk = Desk::new(db).await;
    let opens = async |instant: &str| desk.opens(desk.brightfield, instant).await;
    let before = opens("2026-03-08T10:00:00Z").await;
    // The last second of the 9th in Rome, and the first of the 10th.
    let reopened = opens("2026-03-09T22:59:59Z").await;
    let waits = opens("2026-03-09T23:00:00Z").await;
    let solved_at_once = opens("2026-03-10T10:00:00Z").await;
    desk.moves(solved_at_once, &[("resolved", "2026-03-10T11:00:00Z")])
        .await;
    desk.moves(waits, &[("waiting", "2026-03-11T10:00:00Z")])
        .await;
    desk.moves(
        reopened,
        &[
            // The last second of the 11th.
            ("resolved", "2026-03-11T22:59:59Z"),
            ("open", "2026-03-12T10:00:00Z"),
            ("closed", "2026-03-14T10:00:00Z"),
        ],
    )
    .await;
    desk.moves(
        before,
        &[
            ("resolved", "2026-03-12T10:00:00Z"),
            ("closed", "2026-03-13T10:00:00Z"),
        ],
    )
    .await;
    desk.at("2026-03-14T12:00:00Z");

    let days = [Some(2), Some(3), Some(2), Some(2), Some(2), Some(1)];
    let ends = async |query: &str| open_at_ends(&desk.overview(query).await);
    assert_eq!(
        ends("from=2026-03-09&to=2026-03-16").await,
        [&days[..], &[None, None]].concat()
    );
    // The same whichever period a day is in, also one that ended long ago.
    for (day, open) in (9..=14).zip(days) {
        let query = format!("from=2026-03-{day:02}&to=2026-03-{day:02}");
        assert_eq!(ends(&query).await, [open], "{query}");
    }
    // By week: two of February, the one that ends on 8 March, this one and the next.
    assert_eq!(
        ends("from=2026-02-16&to=2026-03-22").await,
        [Some(0), Some(0), Some(1), Some(1), None]
    );
    // By month: until February, March so far and April.
    let year = ends("from=2025-10-01&to=2026-04-30").await;
    assert_eq!(year[..5], [Some(0); 5]);
    assert_eq!(year[5..], [Some(1), None]);
    assert_eq!(ends("from=2027-01-01&to=2027-01-02").await, [None, None]);
}

/// How many tickets were open is not known at an instant before the core kept the changes of state,
/// while a ticket counted is that old: a ticket resolved then is not taken for one that was open
/// ever since. It is known for a customer whose tickets are all newer.
#[sqlx::test]
async fn what_was_open_before_the_history_is_not_known(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let long_solved = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.opens(desk.brightfield, "2026-03-02T11:00:00Z").await;
    desk.opens(oakmont, "2026-03-04T11:00:00Z").await;
    testing::let_tickets_change_past_the_core(&desk.db).await;
    sqlx::query("UPDATE tickets SET state = 'resolved' WHERE number = $1")
        .bind(long_solved)
        .execute(&desk.db)
        .await
        .unwrap();
    desk.at("2026-03-05T10:00:00Z");
    let days = "from=2026-03-01&to=2026-03-05";
    // In the evening of the 3rd in Rome, so known as that day ends; and as the 3rd starts, so known
    // as the 2nd ends.
    for (since, open) in [
        (
            "2026-03-03T17:30:00Z",
            [None, None, Some(1), Some(2), Some(2)],
        ),
        (
            "2026-03-02T23:00:00Z",
            [None, Some(1), Some(1), Some(2), Some(2)],
        ),
    ] {
        desk.keeps_changes_of_state_since(since).await;
        assert_eq!(open_at_ends(&desk.overview(days).await), open, "{since}");
        let of_oakmont = desk.overview(&format!("{days}&customer={oakmont}")).await;
        assert_eq!(
            open_at_ends(&of_oakmont),
            [Some(0), Some(0), Some(0), Some(1), Some(1)]
        );
    }
}

/// The tickets open now, waiting ones included, are told by how many days ago they were opened where
/// the installation is, whatever the period: also over the day the clock changes, 29 March.
#[sqlx::test]
async fn the_open_tickets_are_told_by_how_old_they_are(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut numbers = Vec::new();
    // The first second of the last day of each band in Rome, and the one before it.
    for instant in [
        "2026-03-03T22:59:59Z",
        "2026-03-03T23:00:00Z",
        "2026-03-26T22:59:59Z",
        "2026-03-26T23:00:00Z",
        "2026-03-30T21:59:59Z",
        "2026-03-30T22:00:00Z",
        "2026-04-02T21:59:59Z",
        "2026-04-02T22:00:00Z",
    ] {
        numbers.push(desk.opens(desk.brightfield, instant).await);
    }
    let resolved = desk.opens(desk.brightfield, "2026-04-03T07:00:00Z").await;
    desk.moves(resolved, &[("resolved", "2026-04-03T08:00:00Z")])
        .await;
    desk.moves(numbers[0], &[("waiting", "2026-04-03T08:00:00Z")])
        .await;
    desk.at("2026-04-03T10:00:00Z");
    for query in ["period=7d", "from=2025-01-01&to=2025-01-31"] {
        let overview = desk.overview(query).await;
        assert_eq!(
            overview["open_by_age"],
            json!([
                {"from_days": 0, "to_days": 0, "tickets": 1},
                {"from_days": 1, "to_days": 3, "tickets": 2},
                {"from_days": 4, "to_days": 7, "tickets": 2},
                {"from_days": 8, "to_days": 30, "tickets": 2},
                {"from_days": 31, "to_days": null, "tickets": 1},
            ]),
            "{query}"
        );
        assert_eq!(
            overview["open_now"],
            json!({"tickets": 8, "waiting_for_help_desk": 7, "unassigned": 8}),
            "{query}"
        );
    }
}

/// The tickets at risk now are those of the open ones with a deadline that is at risk, or missed and
/// not ended yet: by the SLA of these tests, with less than an hour of 4 left for the first response
/// or than 6 of 24 for the solution. A deadline that is stopped or has ended, also missed, is no risk,
/// nor is one of a ticket that is resolved. Without an SLA there is no such figure.
#[sqlx::test]
async fn a_ticket_is_at_risk_now_by_its_deadlines_not_ended(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.opens(desk.brightfield, "2026-03-02T09:00:00Z").await;
    assert_eq!(desk.overview("").await["at_risk_now"], Value::Null);
    statistics_sla::gets_its_sla(&desk).await;
    let at_risk = async || {
        desk.at("2026-03-03T12:00:00Z");
        desk.overview("from=2026-01-01&to=2026-01-02").await["at_risk_now"].clone()
    };
    assert_eq!(at_risk().await, 0);
    let opens = async |instant: &str| desk.opens(desk.brightfield, instant).await;
    // Solution due in 6 hours, and in a second less.
    opens("2026-03-02T18:00:00Z").await;
    assert_eq!(at_risk().await, 0);
    opens("2026-03-02T17:59:59Z").await;
    assert_eq!(at_risk().await, 1);
    // Missed two hours ago, until it is resolved.
    let missed = opens("2026-03-02T10:00:00Z").await;
    assert_eq!(at_risk().await, 2);
    // Stopped with an hour left.
    let waits = opens("2026-03-02T13:00:00Z").await;
    assert_eq!(at_risk().await, 3);
    desk.moves(waits, &[("waiting", "2026-03-03T12:00:00Z")])
        .await;
    assert_eq!(at_risk().await, 2);
    desk.moves(missed, &[("resolved", "2026-03-03T12:00:00Z")])
        .await;
    assert_eq!(at_risk().await, 1);
    // First response due in half an hour; one missed and given since, on a ticket with time left for
    // its solution; and one never given, on a ticket resolved.
    desk.writes(ADA, "2026-03-03T08:30:00Z").await;
    assert_eq!(at_risk().await, 2);
    let replied_late = desk.writes(ADA, "2026-03-03T05:00:00Z").await;
    assert_eq!(at_risk().await, 3);
    desk.replies(replied_late, "open", "2026-03-03T12:00:00Z")
        .await;
    assert_eq!(at_risk().await, 2);
    let unanswered = desk.writes(ADA, "2026-03-03T05:00:00Z").await;
    desk.moves(unanswered, &[("resolved", "2026-03-03T06:00:00Z")])
        .await;
    assert_eq!(at_risk().await, 2);
}

/// The tickets at risk now are narrowed to those that have now the topic, the priority and the origin
/// asked for.
#[sqlx::test]
async fn the_tickets_at_risk_now_are_filtered_by_topic_priority_and_origin(db: PgPool) {
    let desk = Desk::new(db).await;
    statistics_sla::gets_its_sla(&desk).await;
    let admin = desk.admin().await;
    let body = json!({"names": {"en": "Badges", "it": "Badge"}});
    let topic = admin
        .does("POST", "/api/topics", body, StatusCode::CREATED)
        .await;
    let badges = topic["id"].as_str().unwrap();
    // By mail; by hand on the topic; by hand and urgent; each with a deadline missed or at risk. And
    // one on the topic with all its time left.
    desk.writes(ADA, "2026-03-03T06:00:00Z").await;
    let on_badges =
        |title: &str| json!({"customer_id": desk.brightfield, "title": title, "topic_id": badges});
    desk.at("2026-03-02T10:00:00Z");
    opened(&desk.admin().await, "/api/tickets", on_badges("Badge")).await;
    let urgent = desk.opens(desk.brightfield, "2026-03-02T11:00:00Z").await;
    desk.gives(urgent, "urgent", "2026-03-02T11:00:00Z").await;
    desk.at("2026-03-03T11:00:00Z");
    opened(&desk.admin().await, "/api/tickets", on_badges("New badge")).await;
    for (filter, open, at_risk) in [
        (String::new(), 4, 3),
        (format!("topic={badges}"), 2, 1),
        ("priority=urgent".to_owned(), 1, 1),
        ("priority=normal".to_owned(), 3, 2),
        ("priority=low".to_owned(), 0, 0),
        ("origin=mail".to_owned(), 1, 1),
        ("origin=agent".to_owned(), 3, 2),
        (format!("origin=agent&priority=normal&topic={badges}"), 2, 1),
        (format!("origin=mail&topic={badges}"), 0, 0),
    ] {
        desk.at("2026-03-03T12:00:00Z");
        let overview = desk.overview(&filter).await;
        let told = (&overview["open_now"]["tickets"], &overview["at_risk_now"]);
        assert_eq!(told, (&json!(open), &json!(at_risk)), "{filter}");
    }
}

/// Of each hour of the week with a ticket: the day, the hour and how many.
fn arrivals(overview: &Value) -> Vec<(String, usize, i64)> {
    let days = overview["arrivals"].as_array().unwrap();
    assert_eq!(days.len(), 7);
    let mut held = Vec::new();
    for day in days {
        let by_hour = day["by_hour"].as_array().unwrap();
        assert_eq!(by_hour.len(), 24);
        for (hour, tickets) in by_hour.iter().enumerate() {
            if tickets != 0 {
                let day = day["day"].as_str().unwrap().to_owned();
                held.push((day, hour, tickets.as_i64().unwrap()));
            }
        }
    }
    let sum: i64 = held.iter().map(|(.., tickets)| tickets).sum();
    assert_eq!(overview["opened"]["value"], sum);
    held
}

/// The tickets opened in the period are told by the day of the week and the hour that the
/// installation's clock read. On the day it goes forward no ticket is in the hour it skips, and on
/// the day it goes back the hour it goes through twice holds the tickets of both times.
#[sqlx::test]
async fn the_tickets_arrive_by_weekday_and_hour_of_the_installation(db: PgPool) {
    let desk = Desk::new(db).await;
    for instant in [
        // Monday 2 March at 9:59:59 and at 10, and the next at 10:30.
        "2026-03-02T08:59:59Z",
        "2026-03-02T09:00:00Z",
        "2026-03-09T09:30:00Z",
        // Tuesday 3 March, half an hour after midnight.
        "2026-03-02T23:30:00Z",
        // Sunday 29 March: 1:59:59, and the second after, at 3.
        "2026-03-29T00:59:59Z",
        "2026-03-29T01:00:00Z",
        // A Monday in summer at 10.
        "2026-07-06T08:00:00Z",
        // Sunday 25 October: 2:30, an hour later 2:30 again, and 3.
        "2026-10-25T00:30:00Z",
        "2026-10-25T01:30:00Z",
        "2026-10-25T02:00:00Z",
    ] {
        desk.opens(desk.brightfield, instant).await;
    }
    let told = |held: &[(&str, usize, i64)]| {
        held.iter()
            .map(|(day, hour, tickets)| ((*day).to_owned(), *hour, *tickets))
            .collect::<Vec<_>>()
    };
    let year = "from=2026-01-01&to=2026-12-31";
    assert_eq!(
        arrivals(&desk.overview(year).await),
        told(&[
            ("monday", 9, 1),
            ("monday", 10, 3),
            ("tuesday", 0, 1),
            ("sunday", 1, 1),
            ("sunday", 2, 2),
            ("sunday", 3, 2),
        ])
    );
    let october = "from=2026-10-25&to=2026-10-25";
    assert_eq!(
        arrivals(&desk.overview(october).await),
        told(&[("sunday", 2, 2), ("sunday", 3, 1)])
    );
    assert_eq!(
        arrivals(&desk.overview("from=2026-03-04&to=2026-03-05").await),
        []
    );
    // Five hours and a half ahead of UTC.
    desk.is_in("Asia/Kolkata").await;
    assert_eq!(
        arrivals(&desk.overview("from=2026-03-02&to=2026-03-03").await),
        told(&[("monday", 14, 2), ("tuesday", 5, 1)])
    );
}

/// The whole Overview of an agent limited to Brightfield is that of a help desk without Oakmont, and
/// a filter on Oakmont finds for them what one on no customer does.
#[sqlx::test]
async fn the_overview_counts_only_the_customers_within_the_access(db: PgPool) {
    let desk = Desk::new(db).await;
    statistics_sla::gets_its_sla(&desk).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, LENA, &[], &access).await;
    let read = async |email: &str, customer: Option<Uuid>| {
        desk.at("2026-03-04T12:00:00Z");
        let customer = customer.map_or(String::new(), |id| id.to_string());
        let uri = "/api/statistics/overview?from=2026-03-01&to=2026-03-05&customer=";
        let agent = desk.signed_in(email).await;
        agent.get(&format!("{uri}{customer}")).await
    };
    let has_some = async |customer: Uuid| {
        let open = desk.opens(customer, "2026-03-02T10:00:00Z").await;
        let solved = desk.opens(customer, "2026-03-03T10:00:00Z").await;
        desk.moves(solved, &[("resolved", "2026-03-04T10:00:00Z")])
            .await;
        open
    };
    let moves = has_some(desk.brightfield).await;
    let admin = "marco@northgate.test";
    let without_oakmont = read(admin, None).await;
    assert_eq!(without_oakmont["at_risk_now"], 1);
    assert_eq!(
        open_at_ends(&without_oakmont),
        [Some(0), Some(1), Some(2), Some(1), None]
    );
    has_some(oakmont).await;
    let whole = read(admin, None).await;
    assert_eq!(whole["at_risk_now"], 2);
    assert_eq!(whole["open_now"]["tickets"], 2);
    assert_eq!(
        open_at_ends(&whole),
        [Some(0), Some(2), Some(4), Some(2), None]
    );
    assert_eq!(read(LENA, None).await, without_oakmont);
    assert_eq!(read(admin, Some(desk.brightfield)).await, without_oakmont);
    assert_eq!(
        read(LENA, Some(oakmont)).await,
        read(LENA, Some(Uuid::new_v4())).await
    );
    assert_eq!(read(LENA, Some(oakmont)).await["at_risk_now"], 0);

    // Moved to Oakmont, a ticket takes with it also the days it was open at Brightfield.
    let to_oakmont = json!({"customer_id": oakmont, "requester": "remove"});
    let uri = format!("/api/tickets/{moves}/customer");
    let admin = desk.signed_in(admin).await;
    admin.does("PUT", &uri, to_oakmont, StatusCode::OK).await;
    let left = read(LENA, None).await;
    assert_eq!(
        open_at_ends(&left),
        [Some(0), Some(0), Some(1), Some(0), None]
    );
    assert_eq!(left["open_now"]["tickets"], 0);
}
