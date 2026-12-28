//! Statistics (docs/domain-rules.md, "Statistics"; ADR 0021) as the page reads them: the period and
//! the filters, and the Overview's figures on small sets where the answer is counted by hand. Each
//! agent reads the figures of the customers of their customer access.
//!
//! The tickets are opened and resolved through the API by the test clock, in Rome's time zone: an
//! hour ahead of UTC until 29 March 2026 and from 25 October, two between them.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::statistics_export::EXPORT;
use super::ticket_origin::opened;
use super::{ADA, Client, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::auth::{OpenedWith, SESSION_COOKIE, open_session};
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::testing;

const OVERVIEW: &str = "/api/statistics/overview";
const SLA: &str = "/api/statistics/sla";
const CUSTOMERS: &str = "/api/statistics/customers";
const TEAM: &str = "/api/statistics/team";
const DONE: StatusCode = StatusCode::NO_CONTENT;

/// A core on the test clock and an Administrator, with a customer.
pub(super) struct Desk {
    pub(super) db: PgPool,
    pub(super) state: AppState,
    pub(super) brightfield: Uuid,
}

impl Desk {
    /// The core kept every change of a ticket's state and priority since long before the tickets.
    pub(super) async fn new(db: PgPool) -> Desk {
        let state = AppState {
            clock: Clock::test(),
            ..AppState::for_tests(&db)
        };
        Client::new(&db).await;
        let desk = Desk {
            brightfield: testing::customer(&db, "Brightfield").await,
            state,
            db,
        };
        desk.keeps_changes_of_state_since("2020-01-01T09:00:00Z")
            .await;
        desk.keeps_changes_of_priority_since("2020-01-01T09:00:00Z")
            .await;
        desk
    }

    /// The release that records the changes of a ticket's state was installed at `instant`.
    pub(super) async fn keeps_changes_of_state_since(&self, instant: &str) {
        self.installed(33, instant).await;
    }

    /// The release that records the changes of a ticket's priority was installed at `instant`.
    pub(super) async fn keeps_changes_of_priority_since(&self, instant: &str) {
        self.installed(76, instant).await;
    }

    async fn installed(&self, migration: i64, instant: &str) {
        sqlx::query(
            "UPDATE _sqlx_migrations SET installed_on = $2::text::timestamptz WHERE version = $1",
        )
        .bind(migration)
        .bind(instant)
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// The installation's time zone is `zone`.
    pub(super) async fn is_in(&self, zone: &str) {
        sqlx::query("UPDATE installation_settings SET time_zone = $1")
            .bind(zone)
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// The clock reads `instant`, before or after what it read.
    pub(super) fn at(&self, instant: &str) {
        let on = OffsetDateTime::parse(instant, &Rfc3339).unwrap() - self.state.clock.now();
        match on.try_into() {
            Ok(on) => self.state.clock.advance(on),
            Err(_) => self.state.clock.set_back(on.unsigned_abs()),
        }
    }

    /// The agent with this address, in a session opened just now by the clock.
    pub(super) async fn signed_in(&self, email: &str) -> Client {
        let agent: Uuid = sqlx::query_scalar("SELECT id FROM agents WHERE email = $1")
            .bind(email)
            .fetch_one(&self.db)
            .await
            .unwrap();
        let now = self.state.clock.now();
        let token = open_session(&self.db, agent, OpenedWith::Password, None, now)
            .await
            .unwrap();
        Client::with_cookie(self.state.clone(), &format!("{SESSION_COOKIE}={token}"))
    }

    pub(super) async fn admin(&self) -> Client {
        self.signed_in("marco@northgate.test").await
    }

    /// The number of a ticket opened by hand for `customer` at `instant`.
    pub(super) async fn opens(&self, customer: Uuid, instant: &str) -> i64 {
        self.at(instant);
        let body = json!({"customer_id": customer, "title": "VPN down"});
        opened(&self.admin().await, "/api/tickets", body).await
    }

    /// The ticket moves to each state at its instant.
    pub(super) async fn moves(&self, number: i64, changes: &[(&str, &str)]) {
        for (state, instant) in changes {
            self.at(instant);
            self.admin().await.moves_as_before(number, state).await;
        }
    }

    pub(super) async fn overview(&self, query: &str) -> Value {
        self.admin().await.get(&format!("{OVERVIEW}?{query}")).await
    }

    /// Of the period `query` asks for: the tickets opened and resolved, each as the figure and the
    /// one of the period before.
    async fn counts(&self, query: &str) -> [(i64, i64); 2] {
        counts(&self.overview(query).await)
    }
}

fn counts(overview: &Value) -> [(i64, i64); 2] {
    ["opened", "resolved"].map(|figure| {
        let of = |when: &str| overview[figure][when].as_i64().unwrap();
        (of("value"), of("before"))
    })
}

/// A period is of whole days of the installation's time zone, both its ends included, whatever the
/// clock does on them: in Rome 28 and 29 March 2026 are 47 hours and 25 October is 25, and in Cairo
/// 24 April has no midnight and starts at one. The instant a day ends at is of the next one, and
/// what comes just before the period is of the period before.
#[sqlx::test]
async fn a_period_is_of_whole_days_of_the_installation_s_time_zone(db: PgPool) {
    let desk = Desk::new(db).await;
    // Opened long before, so that only their solutions can be in the periods.
    let mut old = Vec::new();
    for _ in 0..12 {
        old.push(desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await);
    }
    for (zone, query, instants) in [
        (
            "Europe/Rome",
            "from=2026-03-28&to=2026-03-29",
            [
                "2026-03-27T22:59:59Z",
                "2026-03-27T23:00:00Z",
                "2026-03-29T21:59:59Z",
                "2026-03-29T22:00:00Z",
            ],
        ),
        (
            "Africa/Cairo",
            "from=2026-04-24&to=2026-04-24",
            [
                "2026-04-23T21:59:59Z",
                "2026-04-23T22:00:00Z",
                "2026-04-24T20:59:59Z",
                "2026-04-24T21:00:00Z",
            ],
        ),
        (
            "Europe/Rome",
            "from=2026-10-25&to=2026-10-25",
            [
                "2026-10-24T21:59:59Z",
                "2026-10-24T22:00:00Z",
                "2026-10-25T22:59:59Z",
                "2026-10-25T23:00:00Z",
            ],
        ),
    ] {
        desk.is_in(zone).await;
        for instant in instants {
            desk.opens(desk.brightfield, instant).await;
            desk.moves(old.pop().unwrap(), &[("resolved", instant)])
                .await;
        }
        assert_eq!(desk.counts(query).await, [(2, 1), (2, 1)], "{query}");
    }
}

/// A ready-made period ends today where the installation is, which half an hour before midnight in
/// UTC is the next day in Rome; 30 days when none is asked for. The period before has as many days
/// and ends the day before. Twelve months from a 29 February start on 1 March.
#[sqlx::test]
async fn a_ready_made_period_ends_today_in_the_installation_s_time_zone(db: PgPool) {
    let desk = Desk::new(db).await;
    desk.at("2026-03-10T23:30:00Z");
    let days = |overview: &Value| {
        ["period", "period_before"].map(|period| {
            let day = |end: &str| overview[period][end].as_str().unwrap().to_owned();
            (day("from"), day("to"))
        })
    };
    let expected = |from: &str, to: &str, before_from: &str, before_to: &str| {
        [
            (from.to_owned(), to.to_owned()),
            (before_from.to_owned(), before_to.to_owned()),
        ]
    };
    let thirty = expected("2026-02-10", "2026-03-11", "2026-01-11", "2026-02-09");
    for (query, periods) in [
        ("", thirty.clone()),
        ("period=30d", thirty),
        (
            "period=7d",
            expected("2026-03-05", "2026-03-11", "2026-02-26", "2026-03-04"),
        ),
        (
            "period=90d",
            expected("2025-12-12", "2026-03-11", "2025-09-13", "2025-12-11"),
        ),
        (
            "period=12m",
            expected("2025-03-12", "2026-03-11", "2024-03-12", "2025-03-11"),
        ),
        (
            "from=2026-02-01&to=2026-02-28",
            expected("2026-02-01", "2026-02-28", "2026-01-04", "2026-01-31"),
        ),
    ] {
        assert_eq!(days(&desk.overview(query).await), periods, "{query}");
    }
    desk.at("2028-02-29T12:00:00Z");
    let leap = desk.overview("period=12m").await;
    // 366 days, as many as from 28 February 2026.
    assert_eq!(
        days(&leap),
        expected("2027-03-01", "2028-02-29", "2026-02-28", "2027-02-28")
    );
}

/// The change is in hundredths of the figure of the period before, rounded, but never says that
/// none are left while one is; there is none from zero.
#[sqlx::test]
async fn a_figure_says_its_change_against_the_period_before(db: PgPool) {
    let desk = Desk::new(db).await;
    // On 2, 3, 4 and 5 March 2026: 3 tickets, 4, none and 1.
    for (day, tickets) in [(2, 3), (3, 4), (5, 1)] {
        for _ in 0..tickets {
            let instant = format!("2026-03-0{day}T10:00:00Z");
            desk.opens(desk.brightfield, &instant).await;
        }
    }
    for (day, figure) in [
        (3, json!({"value": 4, "before": 3, "change_percent": 33})),
        (4, json!({"value": 0, "before": 4, "change_percent": -100})),
        (5, json!({"value": 1, "before": 0, "change_percent": null})),
        (6, json!({"value": 0, "before": 1, "change_percent": -100})),
        (7, json!({"value": 0, "before": 0, "change_percent": null})),
    ] {
        let query = format!("from=2026-03-0{day}&to=2026-03-0{day}");
        assert_eq!(desk.overview(&query).await["opened"], figure, "{query}");
    }
    sqlx::query(
        "INSERT INTO tickets (id, customer_id, title, origin, created_at)
         SELECT gen_random_uuid(), $1, 'VPN down', 'agent',
                CASE WHEN n = 0 THEN timestamptz '2026-03-09T10:00:00Z'
                     ELSE '2026-03-08T10:00:00Z' END
         FROM generate_series(0, 1000) n",
    )
    .bind(desk.brightfield)
    .execute(&desk.db)
    .await
    .unwrap();
    assert_eq!(
        desk.overview("from=2026-03-09&to=2026-03-09").await["opened"],
        json!({"value": 1, "before": 1000, "change_percent": -99})
    );
}

/// A ticket counts as resolved once, on the day of its last solution, while that stands: not when
/// it was reopened since, until it is resolved again, and closing it afterwards changes nothing. A
/// ticket closed without being resolved never counts as resolved, also when a solution of its was
/// undone before.
#[sqlx::test]
async fn a_ticket_counts_as_resolved_by_its_last_solution(db: PgPool) {
    let desk = Desk::new(db).await;
    let number = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    let resolved_on = async || {
        let mut days = Vec::new();
        for day in 2..=9 {
            let query = format!("from=2026-03-0{day}&to=2026-03-0{day}");
            let [_, (resolved, _)] = desk.counts(&query).await;
            assert!(resolved <= 1, "{query}");
            if resolved == 1 {
                days.push(day);
            }
        }
        days
    };
    assert!(resolved_on().await.is_empty());
    desk.moves(number, &[("resolved", "2026-03-03T10:00:00Z")])
        .await;
    assert_eq!(resolved_on().await, [3]);
    desk.moves(number, &[("open", "2026-03-04T10:00:00Z")])
        .await;
    assert!(resolved_on().await.is_empty());
    desk.moves(number, &[("waiting", "2026-03-05T10:00:00Z")])
        .await;
    assert!(resolved_on().await.is_empty());
    desk.moves(number, &[("resolved", "2026-03-06T10:00:00Z")])
        .await;
    assert_eq!(resolved_on().await, [6]);
    desk.moves(number, &[("closed", "2026-03-08T10:00:00Z")])
        .await;
    assert_eq!(resolved_on().await, [6]);

    for undone in [
        &[][..],
        &[
            ("resolved", "2026-03-03T10:00:00Z"),
            ("open", "2026-03-04T10:00:00Z"),
        ],
    ] {
        let number = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
        desk.moves(number, undone).await;
        desk.moves(number, &[("closed", "2026-03-07T10:00:00Z")])
            .await;
        assert_eq!(resolved_on().await, [6]);
    }
}

/// Each filter narrows every figure to the tickets that have now what it asks for, and together
/// they all apply: the customer, the topic with those under it, the priority and the origin. An id
/// of nothing there is finds nothing.
#[sqlx::test]
async fn the_figures_are_filtered_by_customer_topic_priority_and_origin(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    desk.at("2026-03-02T10:00:00Z");
    let admin = desk.admin().await;
    let watchtower = addon(
        &desk.db,
        &admin,
        "watchtower",
        &[TICKETS_READ, TICKETS_WRITE],
    )
    .await
    .in_state(desk.state.clone());
    let topic = async |parent: Option<&str>, name: &str| {
        let body = json!({"parent_id": parent, "names": {"en": name, "it": name}});
        let made = StatusCode::CREATED;
        let topic = admin.does("POST", "/api/topics", body, made).await;
        topic["id"].as_str().unwrap().to_owned()
    };
    let badges = topic(None, "Badges").await;
    let lost = topic(Some(&badges), "Lost").await;
    let doors = topic(None, "Doors").await;

    let by_hand = async |customer: Uuid, topic: Option<&str>| {
        let body = json!({"customer_id": customer, "title": "Badge", "topic_id": topic});
        opened(&admin, "/api/tickets", body).await
    };
    let on_badges = by_hand(desk.brightfield, Some(&badges)).await;
    let on_lost = by_hand(oakmont, Some(&lost)).await;
    by_hand(oakmont, Some(&doors)).await;
    let body = json!({"customer_id": desk.brightfield, "title": "Disk full"});
    opened(&watchtower, "/api/addon/tickets", body).await;
    super::portal_messages::e_mail_by(&desk.state.clock, &desk.db, ADA, "Ada", "Printer", None)
        .await;
    for (number, priority) in [(on_badges, "urgent"), (on_lost, "low")] {
        let uri = format!("/api/tickets/{number}/priority");
        admin
            .does("PUT", &uri, json!({"priority": priority}), DONE)
            .await;
        admin.moves(number, "resolved").await;
    }
    // Retired with its past: it is still found, by itself and by the topic above it.
    let uri = format!("/api/topics/{lost}/retire");
    let (status, json) = admin.call("POST", &uri, None).await;
    assert_eq!(status, DONE, "{json}");

    // By where they come from and by priority: each in its order, or the one asked for alone.
    let day = "from=2026-03-02&to=2026-03-02";
    let overview = desk.overview(day).await;
    assert_eq!(
        overview["by_origin"],
        json!([
            {"origin": "mail", "tickets": 1}, {"origin": "portal", "tickets": 0},
            {"origin": "addon", "tickets": 1}, {"origin": "agent", "tickets": 3},
        ])
    );
    assert_eq!(
        overview["by_priority"],
        json!([
            {"priority": "urgent", "tickets": 1}, {"priority": "high", "tickets": 0},
            {"priority": "normal", "tickets": 3}, {"priority": "low", "tickets": 1},
        ])
    );
    let by_hand = desk
        .overview(&format!("{day}&origin=agent&priority=low"))
        .await;
    assert_eq!(
        (&by_hand["by_origin"], &by_hand["by_priority"]),
        (
            &json!([{"origin": "agent", "tickets": 1}]),
            &json!([{"priority": "low", "tickets": 1}])
        )
    );

    let nothing = Uuid::new_v4();
    for (filter, opened, resolved) in [
        (String::new(), 5, 2),
        (format!("customer={}", desk.brightfield), 3, 1),
        (format!("customer={oakmont}"), 2, 1),
        (format!("customer={nothing}"), 0, 0),
        (format!("topic={badges}"), 2, 2),
        (format!("topic={lost}"), 1, 1),
        (format!("topic={doors}"), 1, 0),
        (format!("topic={nothing}"), 0, 0),
        ("priority=urgent".to_owned(), 1, 1),
        ("priority=normal".to_owned(), 3, 0),
        ("priority=high".to_owned(), 0, 0),
        ("origin=agent".to_owned(), 3, 2),
        ("origin=addon".to_owned(), 1, 0),
        ("origin=mail".to_owned(), 1, 0),
        ("origin=portal".to_owned(), 0, 0),
        (
            format!("customer={oakmont}&topic={badges}&priority=low&origin=agent"),
            1,
            1,
        ),
        (format!("customer={oakmont}&priority=urgent"), 0, 0),
    ] {
        let query = format!("from=2026-03-02&to=2026-03-02&{filter}");
        assert_eq!(
            desk.counts(&query).await,
            [(opened, 0), (resolved, 0)],
            "{filter}"
        );
        // What the tickets opened are told by holds each of them once, and those open now are the
        // Team tab's.
        let overview = desk.overview(&query).await;
        let sum = |told: &str| {
            let told = overview[told].as_array().unwrap().iter();
            told.map(|row| row["tickets"].as_i64().unwrap())
                .sum::<i64>()
        };
        assert_eq!(sum("by_origin"), opened, "{filter}");
        assert_eq!(sum("by_priority"), opened, "{filter}");
        assert_eq!(sum("open_by_age"), opened - resolved, "{filter}");
        assert_eq!(
            overview["open_now"]["tickets"],
            opened - resolved,
            "{filter}"
        );
        let team = admin.get(&format!("{TEAM}?{query}")).await;
        assert_eq!(overview["open_now"], team["open_now"], "{filter}");
    }
}

/// The figures of an agent limited to Brightfield are those of a help desk without Oakmont, whose
/// id finds what one that does not exist does, and they need no permission. A ticket is of the
/// customer it has now: moved to Oakmont, it takes its past with it, for every agent.
#[sqlx::test]
async fn the_figures_count_only_the_customers_within_the_access(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let limited = "lena@northgate.test";
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, limited, &[], &access).await;
    agent_with(
        &desk.db,
        "nina@northgate.test",
        &[],
        &CustomerAccess::Only(vec![]),
    )
    .await;
    let mut tickets = Vec::new();
    for customer in [desk.brightfield, desk.brightfield, oakmont] {
        for day in [2, 3] {
            let (from, to) = (
                format!("2026-03-0{day}T10:00:00Z"),
                format!("2026-03-0{day}T11:00:00Z"),
            );
            let number = desk.opens(customer, &from).await;
            desk.moves(number, &[("resolved", &to)]).await;
            tickets.push(number);
        }
    }
    let as_agent = async |email: &str, filter: &str| {
        let uri = format!("{OVERVIEW}?from=2026-03-03&to=2026-03-03&{filter}");
        desk.signed_in(email).await.get(&uri).await
    };
    let (of_brightfield, of_oakmont) = (
        format!("customer={}", desk.brightfield),
        format!("customer={oakmont}"),
    );
    let admin = "marco@northgate.test";
    assert_eq!(counts(&as_agent(admin, "").await), [(3, 3), (3, 3)]);
    assert_eq!(counts(&as_agent(admin, &of_oakmont).await), [(1, 1); 2]);
    assert_eq!(counts(&as_agent(limited, "").await), [(2, 2); 2]);
    assert_eq!(
        counts(&as_agent(limited, &of_brightfield).await),
        [(2, 2); 2]
    );
    let not_there = format!("customer={}", Uuid::new_v4());
    assert_eq!(
        as_agent(limited, &of_oakmont).await,
        as_agent(limited, &not_there).await
    );
    assert_eq!(counts(&as_agent(limited, &of_oakmont).await), [(0, 0); 2]);
    assert_eq!(
        counts(&as_agent("nina@northgate.test", "").await),
        [(0, 0); 2]
    );

    // The one of 3 March, not yet closed.
    let uri = format!("/api/tickets/{}/customer", tickets[1]);
    let to_oakmont = json!({"customer_id": oakmont, "requester": "remove"});
    let ok = StatusCode::OK;
    desk.admin().await.does("PUT", &uri, to_oakmont, ok).await;
    assert_eq!(counts(&as_agent(limited, "").await), [(1, 2); 2]);
    assert_eq!(counts(&as_agent(admin, &of_oakmont).await), [(2, 1); 2]);
}

/// A bucket of an answer: its first and its last day, whether it is a whole one, and the tickets
/// opened and resolved in it.
#[derive(Debug, PartialEq, Deserialize)]
struct Bucket {
    from: String,
    to: String,
    whole: bool,
    opened: i64,
    resolved: i64,
}

impl Bucket {
    fn counts(&self) -> (i64, i64) {
        (self.opened, self.resolved)
    }
}

/// How long the buckets of an answer are, and each. Together they are the figures over the period,
/// whatever it is.
fn over_time(overview: &Value) -> (String, Vec<Bucket>) {
    let told = &overview["over_time"];
    let buckets: Vec<Bucket> = serde_json::from_value(told["buckets"].clone()).unwrap();
    let figures = ["opened", "resolved"].map(|figure| overview[figure]["value"].as_i64().unwrap());
    let sums = buckets.iter().fold((0, 0), |(opened, resolved), bucket| {
        (opened + bucket.opened, resolved + bucket.resolved)
    });
    assert_eq!(sums, figures.into(), "{}", overview["period"]);
    let size = told["bucket_size"].as_str().unwrap().to_owned();
    (size, buckets)
}

/// The figures over time are by day up to 31 days, by week up to 26 weeks and by month beyond.
/// Weeks go from Monday to Sunday and months are the calendar's, so that the first and the last
/// hold only their days that are in the period, and say so; a bucket with no ticket is there too.
#[sqlx::test]
async fn a_period_is_told_by_day_by_week_or_by_month(db: PgPool) {
    let desk = Desk::new(db).await;
    // 1 March 2026 is a Sunday. Each: the size, how many, the first, the second and the last.
    for (query, size, how_many, some) in [
        (
            "from=2026-03-01&to=2026-03-01",
            "day",
            1,
            [("2026-03-01", "2026-03-01", true); 3],
        ),
        (
            "from=2026-03-01&to=2026-03-31",
            "day",
            31,
            [
                ("2026-03-01", "2026-03-01", true),
                ("2026-03-02", "2026-03-02", true),
                ("2026-03-31", "2026-03-31", true),
            ],
        ),
        // 32 days, of which the first and the last three are of weeks that are not whole.
        (
            "from=2026-03-01&to=2026-04-01",
            "week",
            6,
            [
                ("2026-03-01", "2026-03-01", false),
                ("2026-03-02", "2026-03-08", true),
                ("2026-03-30", "2026-04-01", false),
            ],
        ),
        // 26 weeks from a Monday, and as many days from a Tuesday.
        (
            "from=2026-03-02&to=2026-08-30",
            "week",
            26,
            [
                ("2026-03-02", "2026-03-08", true),
                ("2026-03-09", "2026-03-15", true),
                ("2026-08-24", "2026-08-30", true),
            ],
        ),
        (
            "from=2026-03-03&to=2026-08-31",
            "week",
            27,
            [
                ("2026-03-03", "2026-03-08", false),
                ("2026-03-09", "2026-03-15", true),
                ("2026-08-31", "2026-08-31", false),
            ],
        ),
        // Over the end of a year.
        (
            "from=2026-12-28&to=2027-01-31",
            "week",
            5,
            [
                ("2026-12-28", "2027-01-03", true),
                ("2027-01-04", "2027-01-10", true),
                ("2027-01-25", "2027-01-31", true),
            ],
        ),
        // 26 weeks and a day.
        (
            "from=2026-03-02&to=2026-08-31",
            "month",
            6,
            [
                ("2026-03-02", "2026-03-31", false),
                ("2026-04-01", "2026-04-30", true),
                ("2026-08-01", "2026-08-31", true),
            ],
        ),
        // Three years, with a 29 February in them.
        (
            "from=2025-02-15&to=2028-02-14",
            "month",
            37,
            [
                ("2025-02-15", "2025-02-28", false),
                ("2025-03-01", "2025-03-31", true),
                ("2028-02-01", "2028-02-14", false),
            ],
        ),
    ] {
        let (told, buckets) = over_time(&desk.overview(query).await);
        assert_eq!((told.as_str(), buckets.len()), (size, how_many), "{query}");
        let last = buckets.len() - 1;
        for (at, (from, to, whole)) in [0, 1.min(last), last].into_iter().zip(some) {
            let bucket = Bucket {
                from: from.to_owned(),
                to: to.to_owned(),
                whole,
                opened: 0,
                resolved: 0,
            };
            assert_eq!(buckets[at], bucket, "{query}, {at}");
        }
    }
}

/// A ticket is in the bucket of its day where the installation is, on the days the clock changes
/// too: in Rome 29 March 2026 is 23 hours and 25 October 25. Each instant is the first or the last
/// second of its day, the last ones an hour from where they would be without the change.
#[sqlx::test]
async fn a_ticket_is_in_the_bucket_of_its_day(db: PgPool) {
    let desk = Desk::new(db).await;
    for instant in [
        "2026-03-28T22:59:59Z",
        "2026-03-28T23:00:00Z",
        "2026-03-29T21:59:59Z",
        "2026-03-29T22:00:00Z",
        "2026-10-24T21:59:59Z",
        "2026-10-24T22:00:00Z",
        "2026-10-25T22:59:59Z",
        "2026-10-25T23:00:00Z",
    ] {
        let number = desk.opens(desk.brightfield, instant).await;
        desk.moves(number, &[("resolved", instant)]).await;
    }
    let counted = async |query: &str| {
        let (_, buckets) = over_time(&desk.overview(query).await);
        let held = buckets.iter().filter(|bucket| bucket.counts() != (0, 0));
        held.map(|bucket| (bucket.from.clone(), bucket.opened, bucket.resolved))
            .collect::<Vec<_>>()
    };
    let expected = |held: &[(&str, i64)]| {
        held.iter()
            .map(|(from, tickets)| ((*from).to_owned(), *tickets, *tickets))
            .collect::<Vec<_>>()
    };
    // By day; by week, where each of those Sundays closes a week; and by month.
    for (query, held) in [
        (
            "from=2026-03-27&to=2026-03-31",
            &[("2026-03-28", 1), ("2026-03-29", 2), ("2026-03-30", 1)][..],
        ),
        (
            "from=2026-10-24&to=2026-10-26",
            &[("2026-10-24", 1), ("2026-10-25", 2), ("2026-10-26", 1)],
        ),
        (
            "from=2026-03-01&to=2026-04-15",
            &[("2026-03-23", 3), ("2026-03-30", 1)],
        ),
        (
            "from=2026-10-01&to=2026-11-15",
            &[("2026-10-19", 3), ("2026-10-26", 1)],
        ),
        (
            "from=2026-01-01&to=2026-12-31",
            &[("2026-03-01", 4), ("2026-10-01", 4)],
        ),
    ] {
        assert_eq!(counted(query).await, expected(held), "{query}");
    }
}

/// A ticket opened in a bucket and resolved in another is in each for what it did there; what came
/// before the period is in none. The figures over time are of the tickets the filters and the
/// agent's customer access leave, as the others: an agent limited to Brightfield reads those of a
/// help desk without Oakmont.
#[sqlx::test]
async fn the_buckets_count_what_the_figures_count(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let limited = "lena@northgate.test";
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    agent_with(&desk.db, limited, &[], &access).await;
    let days = "from=2026-03-03&to=2026-03-05";
    let read = async |email: &str, filter: &str| {
        let uri = format!("{OVERVIEW}?{days}&{filter}");
        desk.signed_in(email).await.get(&uri).await
    };
    let by_day = |overview: &Value| {
        let (_, buckets) = over_time(overview);
        let held = buckets.iter().map(Bucket::counts);
        held.collect::<Vec<_>>()
    };
    let admin = "marco@northgate.test";

    let before = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    desk.moves(before, &[("resolved", "2026-03-04T10:00:00Z")])
        .await;
    let number = desk.opens(desk.brightfield, "2026-03-03T10:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-03-05T10:00:00Z")])
        .await;
    let only_brightfield = read(admin, "").await;
    assert_eq!(by_day(&only_brightfield), [(1, 0), (0, 1), (0, 1)]);

    let number = desk.opens(oakmont, "2026-03-05T11:00:00Z").await;
    desk.moves(number, &[("resolved", "2026-03-05T12:00:00Z")])
        .await;
    assert_eq!(by_day(&read(admin, "").await), [(1, 0), (0, 1), (1, 2)]);
    let of_oakmont = format!("customer={oakmont}");
    assert_eq!(
        by_day(&read(admin, &of_oakmont).await),
        [(0, 0), (0, 0), (1, 1)]
    );
    assert_eq!(by_day(&read(admin, "priority=urgent").await), [(0, 0); 3]);
    assert_eq!(read(limited, "").await, only_brightfield);
    assert_eq!(by_day(&read(limited, &of_oakmont).await), [(0, 0); 3]);
}

/// A period or a filter that cannot be is refused with a sentence that says what to give.
#[sqlx::test]
async fn what_cannot_be_asked_is_refused_with_a_sentence(db: PgPool) {
    let desk = Desk::new(db).await;
    let admin = desk.admin().await;
    let one_or_the_other = "A period is either a ready-made one, period, or two days, from and to.";
    let written = "The days of a period are written as year, month and day, such as 2026-11-27, \
                   and are days of the calendar.";
    let years = "A period is within the years 2000 to 2999.";
    let (malformed, refused) = (StatusCode::BAD_REQUEST, StatusCode::CONFLICT);
    for (query, status, why) in [
        (
            "period=14d",
            malformed,
            "The period must be 7d, 30d, 90d or 12m.",
        ),
        ("from=2026-03-02", malformed, one_or_the_other),
        ("to=2026-03-02", malformed, one_or_the_other),
        (
            "period=7d&from=2026-03-02&to=2026-03-03",
            malformed,
            one_or_the_other,
        ),
        ("from=2026-02-30&to=2026-03-03", malformed, written),
        ("from=2026-3-2&to=2026-03-03", malformed, written),
        ("from=2026-03-02&to=tomorrow", malformed, written),
        (
            "from=2026-03-02&to=2026-03-01",
            refused,
            "A period ends on the day it starts or after it.",
        ),
        (
            "from=2023-03-02&to=2026-03-02",
            refused,
            "A period is of at most 3 years.",
        ),
        ("from=1999-12-31&to=2000-01-01", refused, years),
        ("from=0000-01-01&to=0000-01-02", refused, years),
        ("from=9999-12-31&to=9999-12-31", refused, years),
        (
            "customer=Brightfield",
            malformed,
            "Customer must be a customer's id.",
        ),
        ("topic=Badges", malformed, "Topic must be a topic's id."),
        (
            "priority=blocking",
            malformed,
            "The priority must be low, normal, high or urgent.",
        ),
        (
            "origin=phone",
            malformed,
            "The origin must be mail, portal, addon or agent.",
        ),
    ] {
        let answer = admin
            .call("GET", &format!("{OVERVIEW}?{query}"), None)
            .await;
        assert_eq!(answer, (status, json!({"error": why})), "{query}");
        let file = admin.call("GET", &format!("{EXPORT}?{query}"), None).await;
        assert_eq!(file, answer, "{query}");
    }
    // The longest period, the two ends of the years, and empty parameters, which ask for nothing.
    for query in [
        "from=2023-03-02&to=2026-03-01",
        "from=2000-01-01&to=2000-01-01",
        "from=2999-12-31&to=2999-12-31",
        "period=&from=&to=&customer=&topic=&priority=&origin=",
    ] {
        assert_eq!(desk.counts(query).await, [(0, 0), (0, 0)], "{query}");
    }

    desk.is_in("Mars/Olympus").await;
    let why = "The help desk's time zone, Mars/Olympus, is not one the core knows, so it cannot \
               tell what day it is: someone who manages SLAs has to set it again.";
    assert_eq!(
        admin.call("GET", OVERVIEW, None).await,
        (
            refused,
            json!({"error": why, "code": "installation_time_zone_unknown"})
        )
    );
}

/// A ticket resolved before the core kept the changes of state counts as opened and not as
/// resolved, and the answer says from which day the figures are complete, the first whole one,
/// while the period or the one before starts earlier; the figure of resolved tickets is then not
/// compared. Nothing is said when no ticket counted is that old, as on a help desk made with a
/// later release, nor to an agent whose customers have none.
#[sqlx::test]
async fn the_figures_say_from_which_day_they_are_complete(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let access = CustomerAccess::Only(vec![oakmont]);
    agent_with(&desk.db, "lena@northgate.test", &[], &access).await;
    let long_solved = desk.opens(desk.brightfield, "2026-03-02T10:00:00Z").await;
    let solved_later = desk.opens(desk.brightfield, "2026-03-02T11:00:00Z").await;
    desk.moves(solved_later, &[("resolved", "2026-03-05T10:00:00Z")])
        .await;
    desk.opens(oakmont, "2026-03-05T11:00:00Z").await;
    testing::let_tickets_change_past_the_core(&desk.db).await;
    sqlx::query("UPDATE tickets SET state = 'resolved' WHERE number = $1")
        .bind(long_solved)
        .execute(&desk.db)
        .await
        .unwrap();
    // In the evening of 3 March in Rome.
    desk.keeps_changes_of_state_since("2026-03-03T17:30:00Z")
        .await;

    let whole = desk.overview("from=2026-03-01&to=2026-03-05").await;
    assert_eq!(whole["complete_from"], "2026-03-04");
    assert_eq!(whole["opened"]["value"], 3);
    let (_, by_day) = over_time(&whole);
    let on = |day: &str| {
        by_day
            .iter()
            .find(|bucket| bucket.from == day)
            .unwrap()
            .counts()
    };
    assert_eq!(on("2026-03-02"), (2, 0));
    assert_eq!(on("2026-03-05"), (1, 1));
    assert_eq!(
        whole["resolved"],
        json!({"value": 1, "before": null, "change_percent": null})
    );
    // Only the period before starts too early; then neither does.
    let day = desk.overview("from=2026-03-04&to=2026-03-04").await;
    assert_eq!(day["complete_from"], "2026-03-04");
    assert_eq!(day["resolved"]["before"], Value::Null);
    let day = desk.overview("from=2026-03-05&to=2026-03-05").await;
    assert_eq!(day["complete_from"], Value::Null);
    assert_eq!(
        day["resolved"],
        json!({"value": 1, "before": 0, "change_percent": null})
    );

    let uri = format!("{OVERVIEW}?from=2026-03-01&to=2026-03-05");
    let of_oakmont = desk.signed_in("lena@northgate.test").await.get(&uri).await;
    assert_eq!(of_oakmont["complete_from"], Value::Null);
    let filtered = desk
        .overview(&format!("from=2026-03-01&to=2026-03-05&customer={oakmont}"))
        .await;
    assert_eq!(filtered, of_oakmont);

    // Kept since a midnight: that day is whole. Since before every ticket: nothing is missing.
    desk.keeps_changes_of_state_since("2026-03-02T23:00:00Z")
        .await;
    let whole = desk.overview("from=2026-03-01&to=2026-03-05").await;
    assert_eq!(whole["complete_from"], "2026-03-03");
    desk.keeps_changes_of_state_since("2026-03-02T09:00:00Z")
        .await;
    let whole = desk.overview("from=2026-03-01&to=2026-03-05").await;
    assert_eq!(whole["complete_from"], Value::Null);
}

/// Statistics are for agents: neither a requester of the portal, nor an add-on, nor someone not
/// signed in reads them.
#[sqlx::test]
async fn only_agents_read_statistics(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;
    let watchtower = addon(&db, &api, "watchtower", &[TICKETS_READ]).await;
    let nobody = Client::anonymous(AppState::for_tests(&db));
    for client in [&ada, &watchtower, &nobody] {
        for tab in [OVERVIEW, SLA, CUSTOMERS, TEAM, EXPORT] {
            let (status, _) = client.call("GET", tab, None).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{tab}");
        }
    }
    for tab in [OVERVIEW, SLA, CUSTOMERS, TEAM] {
        api.get(tab).await;
    }
}
