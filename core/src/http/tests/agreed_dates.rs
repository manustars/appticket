//! A ticket waiting for an intervention agreed for a date returns to Open by itself on that day
//! (docs/domain-rules.md, "Tickets"; ADR 0020): at which instant, once whatever happens at the same
//! moment, and as a change the product made, in the ticket's history and for add-ons.
//!
//! The step is run by hand here, as the core does every minute. The test clock starts on Monday
//! 2 March 2026 at 10:00 in Rome, 09:00 in UTC.

use std::sync::{Arc, Mutex};

use axum::Json;
use axum::http::StatusCode;
use axum::routing::post;
use serde_json::{Value, json};
use sqlx::PgPool;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

use super::slas::{make, office_hours};
use super::ticket_deadlines::{Desk, forget_the_time_zone};
use super::ticket_origin::opened;
use super::{ADA, Client, addon};
use crate::addons::{TICKET_STATE_CHANGED, TICKETS_READ, TICKETS_WRITE};
use crate::agreed_dates::{return_due, return_due_by};
use crate::testing;

const AGREED: &str = "agreed_intervention";
/// The Tuesday after the test clock starts, and when its coverage starts under `office_hours`.
const TUESDAY: &str = "2026-03-03";
const TUESDAY_OPENS: &str = "2026-03-03T07:30:00Z";

/// The step runs once; how many tickets returned.
async fn runs(desk: &Desk) -> usize {
    return_due(&desk.db, &desk.state.clock).await.unwrap()
}

async fn state(desk: &Desk, number: i64) -> String {
    let ticket = desk.admin.get(&format!("/api/tickets/{number}")).await;
    ticket["state"].as_str().unwrap().to_owned()
}

/// The changes of the ticket `number` made by the product, newest first.
async fn returns(desk: &Desk, number: i64) -> Vec<Value> {
    let uri = format!("/api/tickets/{number}/history");
    let read = desk.admin.get(&uri).await;
    let changes = read.as_array().unwrap().iter();
    let by_product = changes.filter(|change| change["made_by"]["kind"] == "product");
    by_product.cloned().collect()
}

/// A content whose coverage is on every day but Sunday, from `opens` to 20:00, and whose times for an
/// urgent ticket count at all hours.
fn from(opens: &str) -> Value {
    let mut content = office_hours();
    let days = [
        "monday",
        "tuesday",
        "wednesday",
        "thursday",
        "friday",
        "saturday",
    ];
    let coverage = days.map(|day| json!({"day": day, "opens": opens, "closes": "20:00"}));
    content["coverage"] = json!(coverage);
    content["times"]["urgent"]["at_all_hours"] = json!(true);
    content
}

/// Runs the step a second before each instant and at it: each ticket waits until its own instant,
/// and returns then. The instants are in order.
async fn return_at(desk: &Desk, tickets: &[(i64, &str, &str)]) {
    for &(number, instant, what) in tickets {
        let before = OffsetDateTime::parse(instant, &Rfc3339).unwrap() - Duration::SECOND;
        let before = before.format(&Rfc3339).unwrap();
        desk.at(&before);
        runs(desk).await;
        assert_eq!(state(desk, number).await, "waiting", "{what}, before");
        desk.at(instant);
        assert!(runs(desk).await > 0, "{what}");
        assert_eq!(state(desk, number).await, "open", "{what}");
        let change = &returns(desk, number).await[0];
        assert_eq!(change["at"], instant, "{what}: by the core's clock");
    }
}

/// While there is no SLA a ticket returns as its day starts, in the installation's time zone, also
/// after the clocks went forward.
#[sqlx::test]
async fn without_any_sla_a_ticket_returns_as_the_day_starts(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut tickets = Vec::new();
    for (date, instant) in [
        (TUESDAY, "2026-03-02T23:00:00Z"),
        ("2026-03-07", "2026-03-06T23:00:00Z"),
        ("2026-03-30", "2026-03-29T22:00:00Z"),
    ] {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(date)).await;
        tickets.push((number, instant, date));
    }
    return_at(&desk, &tickets).await;
}

/// A ticket returns as the coverage of its own SLA starts that day, whichever the default is; and as
/// the day does where that SLA has none, on a day without hours, a national holiday or a day closed
/// by hand.
#[sqlx::test]
async fn a_ticket_returns_as_the_coverage_of_its_sla_starts(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", from("07:00")).await;
    let mut content = office_hours();
    content["closed_days"] = json!(["2026-03-19"]);
    let office = make(&desk.admin, "Office", content).await;
    desk.chooses(json!({"choice": "named", "sla_id": office}))
        .await;
    let mut tickets = Vec::new();
    for (date, instant, what) in [
        (TUESDAY, TUESDAY_OPENS, "in winter time"),
        ("2026-03-07", "2026-03-06T23:00:00Z", "a Saturday"),
        ("2026-03-19", "2026-03-18T23:00:00Z", "a day closed by hand"),
        ("2026-03-30", "2026-03-30T06:30:00Z", "in summer time"),
        ("2026-04-06", "2026-04-05T22:00:00Z", "Easter Monday"),
        ("2026-10-26", "2026-10-26T07:30:00Z", "in winter time again"),
    ] {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(date)).await;
        tickets.push((number, instant, what));
    }
    return_at(&desk, &tickets).await;
}

/// A ticket without an SLA, as an add-on's or one of a customer who has none, returns as the coverage
/// of the default SLA starts, as it reads on the day; one of a priority that counts at all hours
/// returns as the coverage starts too.
#[sqlx::test]
async fn a_ticket_without_an_sla_goes_by_the_default_one(db: PgPool) {
    let desk = Desk::new(db).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let uri = format!("/api/customers/{oakmont}/sla");
    desk.puts(&uri, json!({"choice": "none"})).await;
    let scopes = [TICKETS_READ, TICKETS_WRITE];
    let watchtower = addon(&desk.db, &desk.admin, "watchtower", &scopes).await;

    // Its own: the SLA as it read when the ticket was opened, whatever is edited or retired since.
    let standard = make(&desk.admin, "Standard", from("10:00")).await;
    let urgent = desk.opens(desk.brightfield).await;
    desk.gives(urgent, "urgent").await;
    desk.edits(&standard, from("08:00")).await;
    let body = json!({"customer_id": desk.brightfield, "title": "Disk full"});
    let its = opened(&watchtower, "/api/addon/tickets", body).await;
    let none = desk.opens(oakmont).await;
    for number in [urgent, its, none] {
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
    }
    let early = make(&desk.admin, "Early", from("07:00")).await;
    let make_default = format!("/api/slas/{early}/default");
    desk.admin
        .does("POST", &make_default, json!({}), StatusCode::NO_CONTENT)
        .await;
    let retire = format!("/api/slas/{standard}/retire");
    desk.admin
        .does("POST", &retire, json!({}), StatusCode::NO_CONTENT)
        .await;

    desk.at("2026-03-03T05:59:59Z");
    assert_eq!(runs(&desk).await, 0);
    desk.at("2026-03-03T06:00:00Z");
    assert_eq!(runs(&desk).await, 2);
    for number in [its, none] {
        assert_eq!(state(&desk, number).await, "open");
    }
    desk.waits_for(none, AGREED, Some("2026-03-08")).await;
    return_at(
        &desk,
        &[
            (urgent, "2026-03-03T09:00:00Z", "its own SLA"),
            (none, "2026-03-07T23:00:00Z", "a Sunday, without coverage"),
        ],
    )
    .await;
}

/// What a ticket waits for when the day comes is what counts: another date, another reason, which a
/// reply gives too, another customer's SLA. One that left Waiting before returns nowhere, also
/// once it waits again for something else, and nor does one that waits for no date.
#[sqlx::test]
async fn what_changed_while_the_ticket_waited_counts(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let oakmont = testing::customer(&desk.db, "Oakmont").await;
    let early = make(&desk.admin, "Early", from("07:00")).await;
    let uri = format!("/api/customers/{oakmont}/sla");
    desk.puts(&uri, json!({"choice": "named", "sla_id": early}))
        .await;

    let waits = async || {
        let number = desk.ada_writes().await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        number
    };
    let (postponed, supplier, answered) = (waits().await, waits().await, waits().await);
    let (reopened, resolved, closed) = (waits().await, waits().await, waits().await);
    let moved = desk.opens(desk.brightfield).await;
    desk.waits_for(moved, AGREED, Some(TUESDAY)).await;
    desk.waits_for(postponed, AGREED, Some("2026-03-04")).await;
    desk.waits_for(supplier, "third_party", None).await;
    desk.replies(answered, "waiting").await;
    desk.admin.moves(reopened, "open").await;
    desk.admin.moves(resolved, "resolved").await;
    desk.admin.moves(closed, "closed").await;
    desk.moves_to(moved, oakmont, "remove").await;

    return_at(
        &desk,
        &[(moved, "2026-03-03T06:00:00Z", "the new customer's SLA")],
    )
    .await;
    desk.at("2026-03-03T12:00:00Z");
    assert_eq!(runs(&desk).await, 0);
    for (number, stays) in [
        (postponed, "waiting"),
        (supplier, "waiting"),
        (answered, "waiting"),
        (reopened, "open"),
        (resolved, "resolved"),
        (closed, "closed"),
    ] {
        assert_eq!(state(&desk, number).await, stays, "ticket {number}");
        assert_eq!(returns(&desk, number).await, [] as [Value; 0]);
    }
    return_at(
        &desk,
        &[(postponed, "2026-03-04T07:30:00Z", "the other date")],
    )
    .await;
}

/// A ticket put in Waiting for today once the coverage has started returns the next time the step
/// runs, as its instant has come. So does, on whatever later day the core runs again, one whose date
/// went by while it did not, at the instant it runs.
#[sqlx::test]
async fn a_ticket_whose_instant_went_by_returns_at_once(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let today = desk.opens(desk.brightfield).await;
    desk.waits_for(today, AGREED, Some("2026-03-02")).await;
    assert_eq!(runs(&desk).await, 1);
    assert_eq!(state(&desk, today).await, "open");

    // More than are read at a time.
    let mut tickets = Vec::new();
    for _ in 0..5 {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    // On a Sunday, before any coverage.
    desk.at("2026-03-08T03:00:00Z");
    let returned = return_due_by(&desk.db, &desk.state.clock, 2).await;
    assert_eq!(returned.unwrap(), 5);
    for number in tickets {
        assert_eq!(
            returns(&desk, number).await[0]["at"],
            "2026-03-08T03:00:00Z"
        );
    }
}

/// The product made the change, as the history and the add-ons told of it say, the reason of the
/// change to Waiting with it. The ticket is again among those that wait for the help desk, whose turn
/// it is since then, and its solution time runs on.
#[sqlx::test]
async fn the_product_made_the_change(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let events: Arc<Mutex<Vec<Value>>> = Arc::default();
    let received = events.clone();
    let fake = axum::Router::new().route(
        "/events",
        post(move |Json(event): Json<Value>| async move {
            received.lock().unwrap().push(event);
        }),
    );
    let url = testing::serve(fake).await;
    let kinds = [TICKET_STATE_CHANGED.into()];
    crate::addons::register(&db, "watchtower", &url, &kinds, &[])
        .await
        .unwrap();
    let number = desk.opens(desk.brightfield).await;
    desk.at("2026-03-02T10:00:00Z");
    desk.waits_for(number, AGREED, Some(TUESDAY)).await;
    desk.at(TUESDAY_OPENS);
    assert_eq!(runs(&desk).await, 1);

    let change = json!({"kind": "state", "old": "waiting", "new": "open",
                        "waiting_reason": null, "agreed_date": null});
    let made = json!({"at": TUESDAY_OPENS, "change": change, "made_by": {"kind": "product"}});
    assert_eq!(returns(&desk, number).await, [made]);
    let ticket = desk.admin.get(&format!("/api/tickets/{number}")).await;
    for (field, value) in [
        ("state", json!("open")),
        ("waiting_reason", Value::Null),
        ("agreed_date", Value::Null),
    ] {
        assert_eq!(ticket[field], value, "{field}");
    }
    let open = desk.admin.get("/api/tickets?state=open").await;
    assert_eq!(open[0]["number"], number, "in Waiting for you");
    assert_eq!(open[0]["turn_since"], TUESDAY_OPENS);
    // Of three working days, 28 hours and a half, one hour was used on Monday.
    assert_eq!(
        desk.stands(number).await,
        "Standard 1: solution by 2026-03-05T16:00:00Z running"
    );

    let client = crate::addons::http_client().unwrap();
    crate::addons::deliver_due(&db, &client).await.unwrap();
    let mut told: Vec<Value> = events.lock().unwrap().drain(..).collect();
    told.retain(|event| event["data"]["ticket_number"] == number);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[0]["data"]["waiting_reason"], AGREED);
    assert_eq!(told[0]["data"]["agreed_date"], TUESDAY);
    assert_eq!(told[1]["kind"], "ticket.state_changed");
    assert_eq!(
        told[1]["data"],
        json!({"ticket_number": number, "old_state": "waiting", "new_state": "open",
               "changed_by": {"kind": "product"}})
    );
}

/// Runs of the step at the same moment, as of two replicas of the core, return each ticket once.
#[sqlx::test]
async fn two_runs_that_overlap_return_a_ticket_once(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let mut tickets = Vec::new();
    for _ in 0..6 {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    desk.at(TUESDAY_OPENS);
    let (one, other) = tokio::join!(runs(&desk), runs(&desk));
    assert_eq!(one + other, 6);
    for number in tickets {
        assert_eq!(returns(&desk, number).await.len(), 1);
    }
    let told = testing::state_changes(&db).await;
    assert_eq!(told.len(), 12, "each put in Waiting and returned");
}

/// A ticket another change holds is not waited for: the ones after it return, and it does the next
/// time, unless that change was a requester's message that reopened it, which then reopened it alone.
/// A message that comes after the return finds the ticket open.
#[sqlx::test]
async fn a_ticket_that_is_held_keeps_no_other_waiting(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    testing::requester(&db, desk.brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;
    let ada = ada.in_state(desk.state.clone());
    let mut tickets = Vec::new();
    for _ in 0..3 {
        let number = desk.ada_writes().await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    let [held, written_on, free] = tickets[..] else {
        panic!("{tickets:?}");
    };
    desk.at(TUESDAY_OPENS);
    let hold = async |number: i64| {
        let mut holder = db.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM tickets WHERE number = $1 FOR UPDATE")
            .bind(number)
            .execute(&mut *holder)
            .await
            .unwrap();
        holder
    };
    let (holder, before_the_message) = (hold(held).await, hold(written_on).await);
    let writes = ada.writes_in_the_portal(written_on);
    let meanwhile = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        assert_eq!(runs(&desk).await, 1);
        assert_eq!(state(&desk, free).await, "open");
        for number in [held, written_on] {
            assert_eq!(state(&desk, number).await, "waiting");
        }
        before_the_message.commit().await.unwrap();
    };
    tokio::join!(writes, meanwhile);
    holder.commit().await.unwrap();

    assert_eq!(runs(&desk).await, 1);
    ada.writes_in_the_portal(held).await;
    assert_eq!(runs(&desk).await, 0);
    for (number, by_product) in [(held, 1), (written_on, 0), (free, 1)] {
        assert_eq!(state(&desk, number).await, "open");
        assert_eq!(returns(&desk, number).await.len(), by_product);
        let history = format!("/api/tickets/{number}/history");
        let history = desk.admin.get(&history).await;
        assert_eq!(history.as_array().unwrap().len(), 2, "reopened once");
    }
}

/// A ticket that changed after the step read it, and before its turn, waits on: one put off, one
/// moved to a customer whose coverage starts later, one that waits for something else. The step is
/// kept at the first ticket meanwhile, by an add-on to tell of it that another change holds.
#[sqlx::test]
async fn a_ticket_that_changed_since_it_was_read_does_not_return(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let late = make(&desk.admin, "Late", from("10:00")).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let uri = format!("/api/customers/{oakmont}/sla");
    desk.puts(&uri, json!({"choice": "named", "sla_id": late}))
        .await;
    let mut tickets = Vec::new();
    for _ in 0..4 {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    let [first, postponed, moved, supplier] = tickets[..] else {
        panic!("{tickets:?}");
    };
    let kinds = [TICKET_STATE_CHANGED.into()];
    crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &kinds, &[])
        .await
        .unwrap();
    desk.at(TUESDAY_OPENS);
    let mut holder = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM addons FOR UPDATE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let changes = async {
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        desk.waits_for(postponed, AGREED, Some("2026-03-20")).await;
        desk.moves_to(moved, oakmont, "remove").await;
        desk.waits_for(supplier, "third_party", None).await;
        holder.commit().await.unwrap();
    };
    let (returned, ()) = tokio::join!(runs(&desk), changes);
    assert_eq!(returned, 1);
    assert_eq!(state(&desk, first).await, "open");
    for number in [postponed, moved, supplier] {
        assert_eq!(state(&desk, number).await, "waiting", "ticket {number}");
    }
    assert_eq!(runs(&desk).await, 0, "nor the next time");
}

/// When the coverage of an SLA cannot be told, as with a country the core does not know any more, the
/// tickets that wait for today under it stay as they were, with one warning, and return once it can;
/// one whose date went by returns all the same.
#[sqlx::test]
async fn an_sla_that_cannot_be_read_keeps_only_its_own_tickets(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let mut tickets = Vec::new();
    for date in ["2026-03-04", "2026-03-04", TUESDAY] {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(date)).await;
        tickets.push(number);
    }
    desk.at("2026-03-04T09:00:00Z");
    for change in [
        "ALTER TABLE installation_settings DROP CONSTRAINT installation_settings_country_check",
        "UPDATE installation_settings SET country = 'XX'",
    ] {
        sqlx::query(change).execute(&db).await.unwrap();
    }
    let logs = super::Logs::default();
    {
        let _capturing = logs.capture();
        assert_eq!(runs(&desk).await, 1);
    }
    let told = logs.text();
    assert_eq!(told.matches("cannot be told").count(), 1, "{told}");
    for (number, now) in tickets.iter().zip(["waiting", "waiting", "open"]) {
        assert_eq!(state(&desk, *number).await, now);
    }
    desk.threshold(25).await;
    assert_eq!(runs(&desk).await, 2);
}

/// A ticket that cannot return, as when the database refuses its change, stays as it was and is named
/// in the log; the others return all the same, and it does too once it can.
#[sqlx::test]
async fn a_ticket_that_fails_stops_no_other(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let mut tickets = Vec::new();
    for _ in 0..3 {
        let number = desk.opens(desk.brightfield).await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    let failing = tickets[0];
    let refusal = format!(
        "ALTER TABLE tickets ADD CONSTRAINT refused CHECK (number <> {failing} OR state <> 'open')"
    );
    sqlx::query(sqlx::AssertSqlSafe(refusal))
        .execute(&db)
        .await
        .unwrap();
    desk.at(TUESDAY_OPENS);
    let logs = super::Logs::default();
    {
        let _capturing = logs.capture();
        assert_eq!(runs(&desk).await, 2);
    }
    let told = logs.text();
    assert!(told.contains(&format!("ticket={failing} ")), "{told}");
    assert_eq!(state(&desk, failing).await, "waiting");
    assert_eq!(returns(&desk, failing).await, [] as [Value; 0]);

    sqlx::query("ALTER TABLE tickets DROP CONSTRAINT refused")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(runs(&desk).await, 1);
    assert_eq!(state(&desk, failing).await, "open");
}

/// While the core does not know the installation's time zone it cannot tell the day: no ticket
/// returns, and they do once a time zone is set again.
#[sqlx::test]
async fn without_a_time_zone_no_ticket_returns_until_one_is_set(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let number = desk.opens(desk.brightfield).await;
    desk.waits_for(number, AGREED, Some(TUESDAY)).await;
    desk.at("2026-03-04T09:00:00Z");
    forget_the_time_zone(&db).await;
    let refused = return_due(&db, &desk.state.clock).await.unwrap_err();
    assert!(refused.to_string().contains("time zone"), "{refused}");
    assert_eq!(state(&desk, number).await, "waiting");
    desk.threshold(25).await;
    assert_eq!(runs(&desk).await, 1);
    assert_eq!(state(&desk, number).await, "open");
}
