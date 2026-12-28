//! How the deadlines of the last 90 days would have gone with another content of their SLA
//! (docs/domain-rules.md, "Statistics" and "SLAs"; ADR 0019), as who edits it reads it before saving:
//! on small sets where the answer is counted by hand, beside the SLA tab of the statistics.
//!
//! The help desk is in Rome, an hour ahead of UTC on these days of March 2026, of which the 9th is a
//! Monday. What an answer says is told as `first 1/2 -> 2/2, solution 0/1 -> 1/1`: how many deadlines
//! were met of those counted, as they were and as they would have been.

use std::time::Duration;

use axum::http::{StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::ADA;
use super::slas::{answer, conflict, make, office_hours};
use super::statistics::Desk;
use super::statistics_sla::{at_all_hours, desk};
use crate::agreed_dates::return_due;
use crate::http::what_ifs::{Limits, WhatIfs};
use crate::statistics::{self, GivenUp, Limited};
use crate::testing;

/// `content` with the times of normal tickets in place of its own, in hours; none of a kind for no
/// deadline.
fn normal(mut content: Value, first_response: Option<i32>, solution: Option<i32>) -> Value {
    let hours = |amount: Option<i32>| amount.map(|n| json!({"amount": n, "unit": "hours"}));
    content["times"]["normal"]["first_response"] = json!(hours(first_response));
    content["times"]["normal"]["solution"] = json!(hours(solution));
    content
}

/// The two kinds of deadline, as they were and as they would have been.
fn told(shares: &Value) -> String {
    let share = |share: &Value| format!("{}/{}", share["met"], share["of"]);
    let of = |kind: &str| {
        let kind = &shares[kind];
        format!("{} -> {}", share(&kind["was"]), share(&kind["would_be"]))
    };
    format!(
        "first {}, solution {}",
        of("first_response"),
        of("solution")
    )
}

impl Desk {
    /// The id of the SLA with this name.
    async fn sla_called(&self, name: &str) -> String {
        let slas = self.admin().await.get("/api/slas").await;
        let mut slas = slas.as_array().unwrap().iter();
        let sla = slas.find(|sla| sla["name"] == name).unwrap();
        sla["id"].as_str().unwrap().to_owned()
    }

    /// How the SLA `name` would have gone had it said `draft`.
    async fn what_if(&self, name: &str, draft: &Value) -> Value {
        let uri = format!("/api/slas/{}/what-if", self.sla_called(name).await);
        let admin = self.admin().await;
        let (status, json) = admin.call("POST", &uri, Some(draft.clone())).await;
        assert_eq!(status, StatusCode::OK, "{json}");
        json
    }

    /// What happens to each ticket at its instant, in the order of the instants: it goes to a state, or
    /// becomes `urgent`.
    async fn happens(&self, mut all: Vec<(i64, &str, &str)>) {
        all.sort_by_key(|(_, _, instant)| *instant);
        for (number, to, instant) in all {
            if to == "urgent" {
                self.gives(number, to, instant).await;
            } else {
                self.moves(number, &[(to, instant)]).await;
            }
        }
    }

    /// The ticket, which has no requester, moves to `customer` at `instant`.
    async fn moves_to(&self, number: i64, customer: Uuid, instant: &str) {
        self.at(instant);
        let uri = format!("/api/tickets/{number}/customer");
        let to = json!({"customer_id": customer, "requester": "remove"});
        let admin = self.admin().await;
        admin.does("PUT", &uri, to, StatusCode::OK).await;
    }

    async fn would_go(&self, draft: &Value) -> String {
        told(&self.what_if("Standard", draft).await)
    }
}

/// With what the SLA says already, every deadline goes as it went, whatever happened to its ticket:
/// it waited, was reopened, changed priority, moved, was closed, or is past due; and the figures are those of
/// the SLA tab. By priority each counts under the one it was given for, while the tab goes by the one
/// its ticket has now.
#[sqlx::test]
async fn what_the_sla_says_already_changes_nothing(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    // A solution within a working day, nine hours and a half: from 9:00 on Monday, 9:00 on Tuesday.
    let mut content = normal(office_hours(), Some(4), None);
    content["times"]["normal"]["solution"] = json!({"amount": 1, "unit": "working_days"});
    make(&desk.admin().await, "Standard", content.clone()).await;
    let morning = "2026-03-09T08:00:00Z";

    let mut tickets = Vec::new();
    for _ in 0..10 {
        tickets.push(desk.opens(desk.brightfield, morning).await);
    }
    let [
        late,
        reopened,
        raised_late,
        raised,
        again,
        stands,
        stopped,
        _past_due,
        closed,
        moved,
    ] = tickets[..]
    else {
        unreachable!()
    };
    let unanswered = desk.writes(ADA, morning).await;
    let waited = desk.writes(ADA, morning).await;
    desk.replies(waited, "waiting", "2026-03-09T09:00:00Z")
        .await;
    desk.happens(vec![
        // Met: it waited from 10:00 to 9:00 on Tuesday, which leaves it 8:30 hours from there.
        (waited, "open", "2026-03-10T08:00:00Z"),
        (waited, "resolved", "2026-03-10T16:30:00Z"),
        // Missed at its first solution, and so at the end.
        (late, "resolved", "2026-03-10T09:00:00Z"),
        (late, "open", "2026-03-10T10:00:00Z"),
        (late, "resolved", "2026-03-10T11:00:00Z"),
        // Met at its last solution: the days it was resolved do not count.
        (reopened, "resolved", "2026-03-09T09:00:00Z"),
        (reopened, "open", "2026-03-12T08:00:00Z"),
        (reopened, "resolved", "2026-03-12T09:00:00Z"),
        // Missed as a normal ticket, then met as an urgent one, in four hours.
        (raised_late, "urgent", "2026-03-10T09:00:00Z"),
        (raised_late, "resolved", "2026-03-10T12:00:00Z"),
        // Neither as a normal ticket, then missed as an urgent one.
        (raised, "urgent", "2026-03-09T09:00:00Z"),
        (raised, "resolved", "2026-03-09T14:00:00Z"),
        // Solved, raised and reopened, which takes the solution it met away; then closed in time.
        (again, "resolved", "2026-03-09T09:00:00Z"),
        (again, "urgent", "2026-03-09T09:30:00Z"),
        (again, "open", "2026-03-09T10:00:00Z"),
        (again, "closed", "2026-03-09T11:00:00Z"),
        // Solved and then raised: judged at the solution it had.
        (stands, "resolved", "2026-03-09T09:00:00Z"),
        (stands, "urgent", "2026-03-09T10:00:00Z"),
        // Stopped since just after it was opened, and closed in time.
        (stopped, "waiting", "2026-03-09T08:00:01Z"),
        (closed, "closed", "2026-03-09T13:00:00Z"),
        // Never replied to, and closed after five hours.
        (unanswered, "closed", "2026-03-09T13:00:00Z"),
    ])
    .await;
    // Late at Brightfield, then met at Oakmont, which has the same SLA.
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    desk.moves_to(moved, oakmont, "2026-03-13T07:30:00Z").await;
    desk.moves(moved, &[("resolved", "2026-03-13T08:30:00Z")])
        .await;

    desk.at("2026-03-13T10:00:00Z");
    let answer = desk.what_if("Standard", &content).await;
    assert_eq!(told(&answer), "first 1/2 -> 1/2, solution 5/10 -> 5/10");
    let of_priorities: Vec<String> = answer["by_priority"]
        .as_array()
        .unwrap()
        .iter()
        .map(|of| format!("{}: {}", of["priority"].as_str().unwrap(), told(of)))
        .collect();
    assert_eq!(
        of_priorities,
        [
            "urgent: first 0/0 -> 0/0, solution 1/2 -> 1/2",
            "high: first 0/0 -> 0/0, solution 0/0 -> 0/0",
            "normal: first 1/2 -> 1/2, solution 4/8 -> 4/8",
            "low: first 0/0 -> 0/0, solution 0/0 -> 0/0",
        ]
    );
    assert_eq!(answer["by_earlier_versions"], 0);
    let tab = desk.sla("period=90d").await;
    assert_eq!(answer["period"], tab["period"]);
    assert_eq!(answer["to_respect_percent"], tab["to_respect_percent"]);
    for kind in ["first_response", "solution"] {
        for of in ["met", "of", "percent", "respected"] {
            assert_eq!(answer[kind]["was"][of], tab[kind][of], "{kind} {of}");
        }
    }
}

/// One ticket goes through everything that starts, stops, ends or takes away a deadline, slowly and
/// quickly, so that its deadlines are met, missed and neither: before and after each change the draft
/// that says what the SLA says tells what happened. A rule of the deadlines that changes without the
/// what-if fails here.
#[sqlx::test]
async fn a_ticket_that_goes_through_everything_goes_as_it_went(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let mut starts = OffsetDateTime::parse("2026-03-09T08:00:00Z", &Rfc3339).unwrap();
    let mut each = Vec::new();
    for minutes in [20, 90, 5 * 60, 30 * 60] {
        let mut step = 0;
        let mut next = || {
            step += 1;
            let at = starts + time::Duration::minutes(minutes * step);
            let written = |at: OffsetDateTime| at.format(&Rfc3339).unwrap();
            (written(at - time::Duration::seconds(1)), written(at))
        };
        let number = desk.writes(ADA, &next().1).await;
        for (what, to) in [
            ("priority", "urgent"),
            ("reply", "waiting"),
            ("priority", "normal"),
            ("state", "open"),
            ("priority", "urgent"),
            ("state", "resolved"),
            ("state", "open"),
            ("state", "resolved"),
            ("priority", "normal"),
            ("state", "open"),
            ("move", "Oakmont"),
            ("state", "waiting"),
            ("state", "resolved"),
            ("state", "waiting"),
            ("state", "open"),
            ("state", "resolved"),
            ("state", "closed"),
        ] {
            let (just_before, at) = next();
            let goes_as_it_went = async |when: &str| {
                let answer = desk.what_if("Standard", &at_all_hours()).await;
                for shares in [&answer]
                    .into_iter()
                    .chain(answer["by_priority"].as_array().unwrap())
                {
                    for kind in ["first_response", "solution"] {
                        let kind = &shares[kind];
                        assert_eq!(
                            kind["was"], kind["would_be"],
                            "every {minutes} minutes, {when} {what} {to}: {shares}"
                        );
                    }
                }
                told(&answer)
            };
            desk.at(&just_before);
            goes_as_it_went("before").await;
            match what {
                "priority" => desk.gives(number, to, &at).await,
                "reply" => desk.replies(number, to, &at).await,
                "move" => desk.moves_to(number, oakmont, &at).await,
                _ => desk.moves(number, &[(to, &at)]).await,
            }
            let went = goes_as_it_went("after").await;
            if to == "closed" {
                each.push(went);
            }
        }
        starts += time::Duration::minutes(minutes * 20);
    }
    // After each ticket, those before included. In time throughout; then late with the first response as
    // an urgent ticket; then also as a normal one, and with the two solutions as an urgent one; then
    // with all of them.
    assert_eq!(
        each,
        [
            "first 1/1 -> 1/1, solution 1/1 -> 1/1",
            "first 1/2 -> 1/2, solution 2/2 -> 2/2",
            "first 1/4 -> 1/4, solution 3/5 -> 3/5",
            "first 1/6 -> 1/6, solution 3/11 -> 3/11",
        ]
    );
}

/// With other times each deadline is judged by when it ended: a longer time meets some that were
/// missed and a shorter one misses some that were met, one still running included, which would be past
/// due; a time taken away leaves no deadline. Nothing is kept: the SLA says what it said.
#[sqlx::test]
async fn other_times_meet_and_miss_other_deadlines(db: PgPool) {
    let desk = desk(db).await;
    // Replied to after 2 hours and resolved after 12, then after 5 and after 26.
    let quick = desk.writes(ADA, "2026-03-09T08:00:00Z").await;
    desk.replies(quick, "open", "2026-03-09T10:00:00Z").await;
    desk.moves(quick, &[("resolved", "2026-03-09T20:00:00Z")])
        .await;
    let slow = desk.writes(ADA, "2026-03-09T08:00:00Z").await;
    desk.replies(slow, "open", "2026-03-09T13:00:00Z").await;
    desk.moves(slow, &[("resolved", "2026-03-10T10:00:00Z")])
        .await;
    // Open for 12 hours, and an urgent one, whose times stay, resolved after one.
    desk.opens(desk.brightfield, "2026-03-10T10:00:00Z").await;
    let urgent = desk.opens(desk.brightfield, "2026-03-10T10:00:00Z").await;
    desk.gives(urgent, "urgent", "2026-03-10T10:00:00Z").await;
    desk.moves(urgent, &[("resolved", "2026-03-10T11:00:00Z")])
        .await;
    desk.at("2026-03-10T22:00:00Z");
    let before = desk.admin().await.get("/api/slas").await;

    for (first_response, solution, expected) in [
        (Some(4), Some(24), "first 1/2 -> 1/2, solution 2/3 -> 2/3"),
        // Up to the due instant itself.
        (Some(5), Some(26), "first 1/2 -> 2/2, solution 2/3 -> 3/3"),
        (Some(1), Some(12), "first 1/2 -> 0/2, solution 2/3 -> 2/3"),
        (Some(2), Some(11), "first 1/2 -> 1/2, solution 2/3 -> 1/4"),
        (None, Some(24), "first 1/2 -> 0/0, solution 2/3 -> 2/3"),
        (None, None, "first 1/2 -> 0/0, solution 2/3 -> 1/1"),
    ] {
        let draft = normal(at_all_hours(), first_response, solution);
        assert_eq!(desk.would_go(&draft).await, expected, "{draft}");
    }
    let none = normal(at_all_hours(), None, None);
    let answer = desk.what_if("Standard", &none).await;
    assert_eq!(answer["first_response"]["would_be"]["percent"], Value::Null);
    assert_eq!(desk.admin().await.get("/api/slas").await, before);
}

/// The rules that end a deadline are followed again with the draft's time, as what ended it depends on
/// it: a solution missed at first is judged at the last one when it would have been met, one that a
/// change of priority or a closure ended as neither would have been missed, and the other way round,
/// and only the time a ticket did not wait counts.
#[sqlx::test]
async fn a_deadline_is_followed_again_through_its_ticket_s_history(db: PgPool) {
    let desk = desk(db).await;
    let opened = "2026-03-09T08:00:00Z";
    let at = |solution: i32| normal(at_all_hours(), None, Some(solution));

    let mut tickets = Vec::new();
    for _ in 0..4 {
        tickets.push(desk.opens(desk.brightfield, opened).await);
    }
    let [reopened, closed, waited, late] = tickets[..] else {
        unreachable!()
    };
    desk.happens(vec![
        // Resolved after 25 hours, and again after two more.
        (reopened, "resolved", "2026-03-10T09:00:00Z"),
        (reopened, "open", "2026-03-10T10:00:00Z"),
        (reopened, "resolved", "2026-03-10T12:00:00Z"),
        // Closed after 10 hours without a solution.
        (closed, "closed", "2026-03-09T18:00:00Z"),
        // Two hours open around a wait of days.
        (waited, "waiting", "2026-03-09T09:00:00Z"),
        (waited, "open", "2026-03-13T09:00:00Z"),
        (waited, "resolved", "2026-03-13T10:00:00Z"),
        // Six hours before a wait it was resolved from.
        (late, "waiting", "2026-03-09T14:00:00Z"),
        (late, "resolved", "2026-03-13T10:00:00Z"),
    ])
    .await;
    for (hours, solution) in [
        (24, "2/3 -> 2/3"),
        (26, "2/3 -> 2/3"),
        (27, "2/3 -> 3/3"),
        (6, "2/3 -> 2/4"),
        (5, "2/3 -> 1/4"),
        (1, "2/3 -> 0/4"),
    ] {
        let expected = format!("first 0/0 -> 0/0, solution {solution}");
        assert_eq!(desk.would_go(&at(hours)).await, expected, "{hours} hours");
    }

    // Raised after 6 hours without a reply, then replied to within the hour and resolved.
    let raised = desk.writes(ADA, "2026-03-16T08:00:00Z").await;
    desk.gives(raised, "urgent", "2026-03-16T14:00:00Z").await;
    desk.replies(raised, "resolved", "2026-03-16T14:30:00Z")
        .await;
    assert_eq!(
        desk.would_go(&normal(at_all_hours(), Some(4), Some(27)))
            .await,
        "first 1/2 -> 1/2, solution 3/4 -> 4/4"
    );
    assert_eq!(
        desk.would_go(&normal(at_all_hours(), Some(7), Some(27)))
            .await,
        "first 1/2 -> 1/1, solution 3/4 -> 4/4"
    );
}

/// A ticket that the product returned to Open, on the day an intervention was agreed for, runs on from
/// there as one that an agent did.
#[sqlx::test]
async fn a_return_by_the_product_is_followed_as_any_other(db: PgPool) {
    let desk = desk(db).await;
    let number = desk.opens(desk.brightfield, "2026-03-09T08:00:00Z").await;
    desk.at("2026-03-09T09:00:00Z");
    let waits = json!({"state": "waiting", "waiting_reason": "agreed_intervention",
                       "agreed_date": "2026-03-12"});
    desk.puts(&format!("/api/tickets/{number}/state"), waits)
        .await;
    // As the coverage of that day starts; and two hours later it is resolved, after three in all.
    desk.at("2026-03-12T07:30:00Z");
    let returned = return_due(&desk.db, &desk.state.clock).await.unwrap();
    assert_eq!(returned, 1);
    desk.moves(number, &[("resolved", "2026-03-12T09:30:00Z")])
        .await;
    for (hours, solution) in [(24, "1/1 -> 1/1"), (3, "1/1 -> 1/1"), (2, "1/1 -> 0/1")] {
        let draft = normal(at_all_hours(), Some(4), Some(hours));
        let expected = format!("first 0/0 -> 0/0, solution {solution}");
        assert_eq!(desk.would_go(&draft).await, expected, "{hours} hours");
    }
}

/// The draft's own hours count: its coverage, its closed days, national holidays, and all hours for a
/// priority that goes by the clock.
#[sqlx::test]
async fn the_time_counts_in_the_draft_s_hours(db: PgPool) {
    let desk = Desk::new(db).await;
    let content = normal(office_hours(), None, Some(4));
    make(&desk.admin().await, "Standard", content.clone()).await;
    // From 17:00 on Monday, to 11:00 and to 12:00 on Tuesday: 3:30 and 4:30 hours of the coverage.
    let opened = "2026-03-09T16:00:00Z";
    for resolved in ["2026-03-10T10:00:00Z", "2026-03-10T11:00:00Z"] {
        let number = desk.opens(desk.brightfield, opened).await;
        desk.moves(number, &[("resolved", resolved)]).await;
    }
    let solution = |shares: &str| format!("first 0/0 -> 0/0, solution 1/2 -> {shares}");
    assert_eq!(desk.would_go(&content).await, solution("1/2"));

    // Open until 20:00, both take two hours more.
    let mut longer = content.clone();
    longer["coverage"][0]["closes"] = json!("20:00");
    assert_eq!(desk.would_go(&longer).await, solution("0/2"));
    // With Tuesday closed only an hour of Monday counts; so too with no hours on it.
    let mut closed = content.clone();
    closed["closed_days"] = json!(["2026-03-10"]);
    assert_eq!(desk.would_go(&closed).await, solution("2/2"));
    let mut without = content.clone();
    without["coverage"].as_array_mut().unwrap().remove(1);
    assert_eq!(desk.would_go(&without).await, solution("2/2"));
    // By the clock 18 and 19 hours went by.
    let mut always = normal(office_hours(), None, Some(18));
    always["times"]["normal"]["at_all_hours"] = json!(true);
    assert_eq!(desk.would_go(&always).await, solution("1/2"));

    // Easter Monday is a holiday: from 17:00 on Friday 3 April to 12:00 on Tuesday 7, Rome two hours
    // ahead of UTC by then.
    let easter = desk.opens(desk.brightfield, "2026-04-03T15:00:00Z").await;
    desk.moves(easter, &[("resolved", "2026-04-07T09:00:00Z")])
        .await;
    let mut open = content.clone();
    open["national_holidays_closed"] = json!(false);
    let expected = "first 0/0 -> 0/0, solution 2/3 -> 1/3";
    assert_eq!(desk.would_go(&open).await, expected);
}

/// The deadlines are those the SLA gave, of every customer: one a ticket had before it moved to a
/// customer with another SLA is of the SLA it had then.
#[sqlx::test]
async fn the_deadlines_are_those_the_sla_gave_whoever_the_customer(db: PgPool) {
    let desk = desk(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let hartley = testing::customer(&desk.db, "Hartley").await;
    let premium = make(&desk.admin().await, "Premium", at_all_hours()).await;
    let choice = json!({"choice": "named", "sla_id": premium});
    desk.puts(&format!("/api/customers/{oakmont}/sla"), choice)
        .await;
    // Late at Brightfield, and in time from its move to Oakmont.
    let moved = desk.opens(desk.brightfield, "2026-03-09T08:00:00Z").await;
    let other = desk.opens(hartley, "2026-03-10T08:00:00Z").await;
    desk.moves_to(moved, oakmont, "2026-03-10T10:00:00Z").await;
    desk.moves(moved, &[("resolved", "2026-03-10T11:00:00Z")])
        .await;
    desk.moves(other, &[("resolved", "2026-03-10T11:00:00Z")])
        .await;

    let draft = normal(at_all_hours(), None, Some(2));
    assert_eq!(
        desk.would_go(&draft).await,
        "first 0/0 -> 0/0, solution 1/2 -> 0/2"
    );
    assert_eq!(
        told(&desk.what_if("Premium", &draft).await),
        "first 0/0 -> 0/0, solution 1/1 -> 1/1"
    );
}

/// The days are the last 90, of which today is the last, in the installation's time zone: a deadline
/// that ended the day before them does not count, nor does one that has not ended but would have by
/// then. An SLA no ticket had has no deadline and no share.
#[sqlx::test]
async fn only_the_last_90_days_count(db: PgPool) {
    let desk = desk(db).await;
    make(&desk.admin().await, "New", at_all_hours()).await;
    let opened = "2026-03-09T08:00:00Z";
    let before = desk.opens(desk.brightfield, opened).await;
    let first = desk.opens(desk.brightfield, opened).await;
    let reopened = desk.opens(desk.brightfield, opened).await;
    desk.happens(vec![
        // Just before midnight in Rome and at midnight, 90 and 89 days before 7 June.
        (before, "resolved", "2026-03-09T22:59:59Z"),
        (first, "resolved", "2026-03-09T23:00:00Z"),
        // Solved on 9 March after 10 hours, reopened, and waiting since.
        (reopened, "resolved", "2026-03-09T18:00:00Z"),
        (reopened, "open", "2026-03-11T08:00:00Z"),
        (reopened, "waiting", "2026-03-11T09:00:00Z"),
    ])
    .await;
    desk.at("2026-06-07T10:00:00Z");
    let draft = normal(at_all_hours(), None, Some(5));
    let answer = desk.what_if("Standard", &draft).await;
    assert_eq!(told(&answer), "first 0/0 -> 0/0, solution 1/1 -> 0/1");
    assert_eq!(
        answer["period"],
        json!({"from": "2026-03-10", "to": "2026-06-07"})
    );

    let none = desk.what_if("New", &draft).await;
    assert_eq!(told(&none), "first 0/0 -> 0/0, solution 0/0 -> 0/0");
    assert_eq!(none["solution"]["was"]["percent"], Value::Null);
}

/// After an edit the deadlines given before it stay as they were, and the answer says how many there
/// are: so what the SLA says now may give other shares than those there were.
#[sqlx::test]
async fn the_deadlines_of_an_earlier_version_are_told_apart(db: PgPool) {
    let desk = desk(db).await;
    let standard = desk.sla_called("Standard").await;
    let before = desk.opens(desk.brightfield, "2026-03-09T08:00:00Z").await;
    desk.moves(before, &[("resolved", "2026-03-09T18:00:00Z")])
        .await;
    desk.at("2026-03-10T08:00:00Z");
    let edited = normal(at_all_hours(), Some(4), Some(8));
    let admin = desk.admin().await;
    let uri = format!("/api/slas/{standard}/versions");
    admin
        .does("POST", &uri, edited.clone(), StatusCode::CREATED)
        .await;
    let after = desk.opens(desk.brightfield, "2026-03-10T08:00:00Z").await;
    desk.moves(after, &[("resolved", "2026-03-10T09:00:00Z")])
        .await;
    let answer = desk.what_if("Standard", &edited).await;
    assert_eq!(told(&answer), "first 0/0 -> 0/0, solution 2/2 -> 1/2");
    assert_eq!(answer["by_earlier_versions"], 1);
}

/// A draft is refused as saving it would be, with the same sentence, code and part of the SLA; so is
/// one of a retired SLA, and an SLA that does not exist is not found.
#[sqlx::test]
async fn a_draft_is_refused_as_saving_it_is(db: PgPool) {
    let desk = desk(db).await;
    let admin = desk.admin().await;
    let other = make(&admin, "Other", at_all_hours()).await;
    let mut backwards = office_hours();
    backwards["coverage"][1]["closes"] = json!("08:00");
    let mut no_day = office_hours();
    no_day["closed_days"] = json!(["2026-02-30"]);
    let mut never = office_hours();
    never["coverage"] = json!([]);
    for draft in [
        backwards,
        no_day,
        never,
        normal(office_hours(), Some(0), None),
        normal(office_hours(), None, Some(i32::MAX)),
    ] {
        let uri = |of: &str| format!("/api/slas/{other}/{of}");
        let what_if = admin
            .call("POST", &uri("what-if"), Some(draft.clone()))
            .await;
        assert_eq!(what_if.0, StatusCode::CONFLICT, "{}", what_if.1);
        assert!(what_if.1["code"].is_string(), "{}", what_if.1);
        let saved = admin.call("POST", &uri("versions"), Some(draft)).await;
        assert_eq!(what_if, saved);
    }
    let retire = format!("/api/slas/{other}/retire");
    admin
        .does("POST", &retire, Value::Null, StatusCode::NO_CONTENT)
        .await;
    let uri = format!("/api/slas/{other}/what-if");
    assert_eq!(
        answer(&admin, "POST", &uri, Some(office_hours())).await,
        conflict("A retired SLA is not edited.")
    );
    let uri = format!("/api/slas/{}/what-if", Uuid::new_v4());
    let (status, _) = admin.call("POST", &uri, Some(office_hours())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The few what-ifs counted at once leave the rest of the core its connections: another waits for its
/// turn, and is told to try again when it does not come. The database gives up one that takes too long,
/// who asked is told so, and the turn goes to another.
#[sqlx::test]
async fn what_ifs_take_turns_and_end(db: PgPool) {
    let mut desk = desk(db).await;
    let uri = format!("/api/slas/{}/what-if", desk.sla_called("Standard").await);
    let limits = |counted| Limits {
        at_once: 1,
        wait: Duration::ZERO,
        counted,
    };
    desk.state.what_ifs = WhatIfs::with(limits(Duration::from_secs(5)));
    let admin = desk.admin().await;
    let asks = || admin.call_with_headers("POST", &uri, Some(at_all_hours()));

    let mut holder = desk.db.begin().await.unwrap();
    sqlx::query("LOCK TABLE ticket_deadlines IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap();
    // Either may come first; the one refused its turn is told so at once.
    let (one, other) = tokio::join!(asks(), asks());
    let ((refused, headers, why_not), (given_up, _, why)) = if one.2["code"] == "too_many_what_ifs"
    {
        (one, other)
    } else {
        (other, one)
    };
    let too_long = "How the SLA would have gone took too long to count: try again later, or save \
                    without it.";
    assert_eq!(given_up, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(why, json!({"error": too_long, "code": "what_if_too_long"}));
    let others = "How other SLAs would have gone is being counted: try again in a moment.";
    assert_eq!(refused, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        why_not,
        json!({"error": others, "code": "too_many_what_ifs"})
    );
    assert_eq!(headers[header::RETRY_AFTER], "10");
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
    assert_eq!(asks().await.0, StatusCode::OK);
}

/// One that nobody waits for any more ends without an answer.
#[sqlx::test]
async fn a_what_if_given_up_ends(db: PgPool) {
    let desk = desk(db).await;
    let sla = desk.sla_called("Standard").await.parse().unwrap();
    let draft = serde_json::from_value(at_all_hours()).unwrap();
    let answers = async |given_up: &GivenUp| {
        let limited = Limited {
            for_a_query: Duration::from_secs(600),
            given_up: given_up.clone(),
        };
        let now = desk.state.clock.now();
        let answer = statistics::what_if(&desk.db, sla, &draft, limited, now).await;
        answer.unwrap().is_some()
    };
    let given_up = GivenUp::default();
    assert!(answers(&given_up).await);
    given_up.give_up();
    assert!(!answers(&given_up).await);
}
