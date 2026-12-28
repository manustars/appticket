//! A ticket waiting for an intervention agreed for a date (docs/domain-rules.md, "Tickets"; ADR
//! 0020) stays waiting after it: the bench says when the date has come and when it has passed, and
//! lists those whose date has passed first among the waiting ones, on every page of a reading alike.
//!
//! The test clock starts on Monday 2 March 2026 at 10:00 in Rome, 09:00 in UTC.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::slas::{make, office_hours};
use super::ticket_deadlines::{Desk, forget_the_time_zone};
use super::ticket_list_pages::{
    as_cursor, numbers, page, pages, pages_after, read_cursor, refused, rows,
};
use super::{ADA, Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

const AGREED: &str = "agreed_intervention";
const TUESDAY: &str = "2026-03-03";
/// As the Bench reads the waiting tickets, and the whole list in its order.
const WAITING: &str = "state=waiting&order=bench";
const WHOLE: &str = "order=bench";

impl Desk {
    /// A new ticket of Brightfield's that waits for an intervention agreed for `date`.
    async fn agreed_for(&self, date: &str) -> i64 {
        let number = self.opens(self.brightfield).await;
        self.waits_for(number, AGREED, Some(date)).await;
        number
    }

    /// Whether the agreed date of the ticket has come, as its row and the ticket itself both say.
    async fn reached(&self, number: i64) -> Value {
        let ticket = self.admin.get(&format!("/api/tickets/{number}")).await;
        let (list, _) = rows(&self.admin, "order=updated", None).await;
        let row = list.iter().find(|row| row["number"] == number).unwrap();
        for field in ["state", "agreed_date", "agreed_date_reached"] {
            assert_eq!(row.get(field), ticket.get(field), "{field}");
        }
        ticket["agreed_date_reached"].clone()
    }

    async fn numbers(&self, query: &str) -> Vec<i64> {
        page(&self.admin, query, None).await.0
    }

    /// The pages of the list for `query`, whatever their size, hold `expected` in that order.
    async fn reads(&self, query: &str, expected: &[i64]) {
        for limit in 1..=expected.len() + 1 {
            let read = pages(&self.admin, &format!("{query}&limit={limit}")).await;
            let full: Vec<&[i64]> = expected.chunks(limit).collect();
            assert_eq!(read, full, "{query}, pages of {limit}");
        }
    }
}

/// On the day agreed the row and the ticket say that it is today, and from the day after that it has
/// passed, by the installation's time zone, also as the clocks change. The ticket stays waiting,
/// however long after, its solution time stopped, and nothing is in its history or told to add-ons but
/// what the agent did.
#[sqlx::test]
async fn a_ticket_stays_waiting_after_its_date_which_the_bench_says(db: PgPool) {
    let desk = Desk::new(db).await;
    make(&desk.admin, "Standard", office_hours()).await;
    let tuesday = desk.agreed_for(TUESDAY).await;
    let sunday = desk.agreed_for("2026-03-29").await;
    let stopped = desk.stands(tuesday).await;
    assert!(stopped.ends_with("stopped"), "{stopped}");
    for (instant, on_tuesday, on_sunday) in [
        ("2026-03-02T22:59:59Z", Value::Null, Value::Null),
        ("2026-03-02T23:00:00Z", json!("today"), Value::Null),
        ("2026-03-03T22:59:59Z", json!("today"), Value::Null),
        ("2026-03-03T23:00:00Z", json!("passed"), Value::Null),
        // The day the clocks go forward: from midnight to midnight, 23 hours.
        ("2026-03-28T23:00:00Z", json!("passed"), json!("today")),
        ("2026-03-29T21:59:59Z", json!("passed"), json!("today")),
        ("2026-03-29T22:00:00Z", json!("passed"), json!("passed")),
        ("2027-03-01T09:00:00Z", json!("passed"), json!("passed")),
    ] {
        desk.at(instant);
        assert_eq!(desk.reached(tuesday).await, on_tuesday, "{instant}");
        assert_eq!(desk.reached(sunday).await, on_sunday, "{instant}");
        assert_eq!(desk.stands(tuesday).await, stopped, "{instant}");
    }
    assert_eq!(desk.numbers("state=open").await, [] as [i64; 0]);
    let uri = format!("/api/tickets/{tuesday}/history");
    let history = desk.admin.get(&uri).await;
    assert_eq!(history.as_array().unwrap().len(), 1, "{history}");
    assert_eq!(history[0]["made_by"]["kind"], "agent");
    assert_eq!(testing::state_changes(&desk.db).await.len(), 2);
}

/// Another reason, a later date, a reply that leaves the ticket waiting for the customer and whatever
/// takes it out of Waiting take the passed date away; a day that is past is refused as ever, the one
/// the ticket has included.
#[sqlx::test]
async fn what_changes_the_ticket_takes_the_passed_date_away(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    let mut tickets = Vec::new();
    for _ in 0..6 {
        let number = desk.ada_writes().await;
        desk.waits_for(number, AGREED, Some(TUESDAY)).await;
        tickets.push(number);
    }
    let [later, today, supplier, answered, reopened, resolved] = tickets[..] else {
        unreachable!()
    };
    desk.at("2026-03-05T09:00:00Z");
    for number in &tickets {
        assert_eq!(desk.reached(*number).await, "passed");
    }
    let uri = format!("/api/tickets/{later}/state");
    let same = json!({"state": "waiting", "waiting_reason": AGREED, "agreed_date": TUESDAY});
    let why = desk
        .admin
        .does("PUT", &uri, same, StatusCode::CONFLICT)
        .await;
    assert_eq!(why["code"], "agreed_date_past");
    assert_eq!(desk.reached(later).await, "passed", "as it was");

    desk.waits_for(later, AGREED, Some("2026-03-06")).await;
    desk.waits_for(today, AGREED, Some("2026-03-05")).await;
    desk.waits_for(supplier, "third_party", None).await;
    desk.replies(answered, "waiting").await;
    let ada = Client::requester(&desk.db, ADA).await;
    ada.writes_in_the_portal(reopened).await;
    desk.replies(resolved, "resolved").await;
    for (number, reached) in [
        (later, Value::Null),
        (today, json!("today")),
        (supplier, Value::Null),
        (answered, Value::Null),
        (reopened, Value::Null),
        (resolved, Value::Null),
    ] {
        assert_eq!(desk.reached(number).await, reached, "ticket {number}");
    }
    assert_eq!(desk.numbers("state=open").await, [reopened]);
}

/// The waiting tickets whose date has passed come first in their group, the earliest date first and,
/// of one date, the longest wait first; then the others by the longest wait, one agreed for today or
/// for later among them. The other groups are in their places, and pages of any size give each ticket
/// once in that order, whether the group is read by itself, with others or in the whole list.
#[sqlx::test]
async fn the_passed_dates_come_first_in_the_waiting_group(db: PgPool) {
    let desk = Desk::new(db).await;
    let customer = desk.opens(desk.brightfield).await;
    desk.waits_for(customer, "customer", None).await;
    let later = desk.agreed_for("2026-03-20").await;
    let fifth = desk.agreed_for("2026-03-05").await;
    let third = [
        desk.agreed_for(TUESDAY).await,
        desk.agreed_for(TUESDAY).await,
        desk.agreed_for(TUESDAY).await,
    ];
    let fourth = desk.agreed_for("2026-03-04").await;
    let today = desk.agreed_for("2026-03-06").await;
    let (open, another) = (
        desk.opens(desk.brightfield).await,
        desk.opens(desk.brightfield).await,
    );
    let resolved = desk.opens(desk.brightfield).await;
    desk.admin.moves(resolved, "resolved").await;
    let closed = desk.opens(desk.brightfield).await;
    desk.admin.moves(closed, "closed").await;
    // The second of the three waits since later than the others.
    desk.admin.moves(third[1], "open").await;
    desk.waits_for(third[1], AGREED, Some(TUESDAY)).await;

    let by_turn = [
        customer, later, fifth, third[0], third[2], fourth, today, third[1],
    ];
    desk.reads(WAITING, &by_turn).await;

    desk.at("2026-03-06T09:00:00Z");
    let waiting = [
        third[0], third[2], third[1], fourth, fifth, customer, later, today,
    ];
    desk.reads(WAITING, &waiting).await;
    let whole = [&[open, another][..], &waiting, &[resolved, closed]].concat();
    desk.reads(WHOLE, &whole).await;
    let states = "state=resolved,waiting&order=bench";
    desk.reads(states, &whole[2..11]).await;
    desk.reads("state=open&order=bench", &whole[..2]).await;
    desk.reads("state=resolved,closed&order=bench", &whole[10..])
        .await;
    let nobody_s = "assignee=none&q=vpn&state=open,waiting&order=bench";
    desk.reads(nobody_s, &whole[..10]).await;

    // A cursor asked with other states goes on from its place among theirs.
    let (_, cursor) = page(&desk.admin, "order=bench&limit=3", None).await;
    let rest = pages_after(&desk.admin, "state=resolved,closed&order=bench", cursor).await;
    assert_eq!(rest.concat(), [resolved, closed]);
}

/// Which dates have passed is told once for a reading, by the day it began on: a day that ends
/// between two pages moves no ticket, so that each comes once, while a row says how its date stands
/// as it is read. Read again from the first page, the list has the ticket whose date passed at its
/// start.
#[sqlx::test]
async fn a_day_that_ends_between_two_pages_moves_no_ticket(db: PgPool) {
    let desk = Desk::new(db).await;
    let open = desk.opens(desk.brightfield).await;
    let customer = desk.opens(desk.brightfield).await;
    desk.waits_for(customer, "customer", None).await;
    let fourth = desk.agreed_for("2026-03-04").await;
    let third = desk.agreed_for(TUESDAY).await;
    let supplier = desk.opens(desk.brightfield).await;
    desk.waits_for(supplier, "third_party", None).await;

    let before = [third, customer, fourth, supplier];
    let whole = [&[open][..], &before].concat();
    // On Wednesday 4 March at 23:59:59 in Rome, and after its midnight.
    desk.at("2026-03-04T22:59:59Z");
    let mut begun = Vec::new();
    for (query, order) in [(WAITING, &before[..]), (WHOLE, &whole[..])] {
        for limit in 1..order.len() {
            let query = format!("{query}&limit={limit}");
            let (first, cursor) = page(&desk.admin, &query, None).await;
            assert_eq!(first, order[..limit]);
            begun.push((query, limit, order, cursor));
        }
    }
    desk.at("2026-03-04T23:00:00Z");
    for (query, limit, order, cursor) in begun {
        let rest = pages_after(&desk.admin, &query, cursor).await.concat();
        assert_eq!(rest, order[limit..], "{query}");
    }
    desk.reads(WAITING, &[third, fourth, customer, supplier])
        .await;

    // The next midnight, one page further.
    let fifth = desk.agreed_for("2026-03-05").await;
    let query = format!("{WAITING}&limit=4");
    let (_, cursor) = page(&desk.admin, &query, None).await;
    desk.at("2026-03-05T23:00:00Z");
    let (rest, _) = rows(&desk.admin, &query, cursor.as_deref()).await;
    assert_eq!(numbers(&rest), [fifth]);
    assert_eq!(rest[0]["agreed_date_reached"], "passed", "as it is now");
}

/// Among the waiting tickets read by themselves no change an agent makes to a ticket hides another
/// one, nor the ticket itself: from among those whose date has passed it only goes further on.
#[sqlx::test]
async fn a_ticket_that_changes_while_the_group_is_read_goes_further_on(db: PgPool) {
    let desk = Desk::new(db).await;
    let mut passed = Vec::new();
    for _ in 0..4 {
        passed.push(desk.agreed_for(TUESDAY).await);
    }
    let customer = desk.opens(desk.brightfield).await;
    desk.waits_for(customer, "customer", None).await;
    desk.at("2026-03-05T09:00:00Z");
    let query = format!("{WAITING}&limit=2");
    let (first, cursor) = page(&desk.admin, &query, None).await;
    assert_eq!(first, passed[..2]);
    // One read already and one not yet no longer have a date that passed.
    desk.waits_for(passed[0], AGREED, Some("2026-03-09")).await;
    desk.waits_for(passed[2], "third_party", None).await;
    let rest = pages_after(&desk.admin, &query, cursor).await.concat();
    assert_eq!(rest, [passed[3], passed[0], passed[2], customer]);
}

/// An agent limited to some customers reads how the dates stand on their tickets only, in the same
/// order, on every page, also after a cursor of an agent with access to all.
#[sqlx::test]
async fn a_limited_agent_reads_it_on_their_customers_tickets_only(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let mut theirs: Vec<i64> = Vec::new();
    let mut others: Vec<i64> = Vec::new();
    for date in ["2026-03-05", "2026-03-04", TUESDAY] {
        let number = desk.opens(oakmont).await;
        desk.waits_for(number, AGREED, Some(date)).await;
        others.push(number);
        theirs.push(desk.agreed_for(date).await);
    }
    theirs.reverse();
    let access = CustomerAccess::Only(vec![desk.brightfield]);
    let work = &[Permission::WorkTickets];
    let lena = agent_with(&db, "lena@northgate.test", work, &access).await;
    let lena = lena.in_state(desk.state.clone());
    desk.at("2026-03-09T09:00:00Z");
    for query in [WAITING, WHOLE] {
        let (read, _) = rows(&lena, query, None).await;
        assert_eq!(numbers(&read), theirs);
        assert!(
            read.iter()
                .all(|row| row["agreed_date_reached"] == "passed")
        );
        let limited = pages(&lena, &format!("{query}&limit=1")).await;
        assert_eq!(limited.concat(), theirs);
    }
    // After Oakmont's of 3 March, the first of all, and before Brightfield's of that day.
    let (first, cursor) = page(&desk.admin, &format!("{WAITING}&limit=1"), None).await;
    assert_eq!(first, [others[2]]);
    let rest = pages_after(&lena, WAITING, cursor).await;
    assert_eq!(rest.concat(), theirs);
    let uri = format!("/api/tickets/{}", others[0]);
    lena.does("GET", &uri, Value::Null, StatusCode::NOT_FOUND)
        .await;
}

/// While the core does not know the installation's time zone no date is said to have come, and the
/// tickets are read all the same, by the longest wait. A reading begun then goes on so once the time
/// zone is set again, and one begun before goes on as it began.
#[sqlx::test]
async fn without_a_time_zone_nothing_is_said_to_have_passed(db: PgPool) {
    let desk = Desk::new(db.clone()).await;
    let customer = desk.opens(desk.brightfield).await;
    desk.waits_for(customer, "customer", None).await;
    let wednesday = desk.agreed_for("2026-03-04").await;
    let tuesday = desk.agreed_for(TUESDAY).await;
    desk.at("2026-03-04T09:00:00Z");
    let query = format!("{WAITING}&limit=1");
    let by_date = [tuesday, customer, wednesday];
    let by_turn = [customer, wednesday, tuesday];
    let (first, known) = page(&desk.admin, &query, None).await;
    assert_eq!(first, by_date[..1]);

    forget_the_time_zone(&db).await;
    assert_eq!(desk.reached(tuesday).await, Value::Null);
    assert_eq!(desk.reached(wednesday).await, Value::Null);
    desk.reads(WAITING, &by_turn).await;
    let rest = pages_after(&desk.admin, &query, known).await.concat();
    assert_eq!(rest, by_date[1..]);
    let (first, unknown) = page(&desk.admin, &query, None).await;
    assert_eq!(first, by_turn[..1]);

    desk.threshold(25).await;
    assert_eq!(desk.reached(tuesday).await, "passed");
    assert_eq!(desk.reached(wednesday).await, "today");
    desk.reads(WAITING, &by_date).await;
    let rest = pages_after(&desk.admin, &query, unknown).await.concat();
    assert_eq!(rest, by_turn[1..]);
}

/// A cursor given by a core of the version before, which knows of no date, goes on in the order it was
/// given in. One made up is refused, or reads what there is after the place it says.
#[sqlx::test]
async fn a_cursor_says_the_day_the_reading_began_on(db: PgPool) {
    let desk = Desk::new(db).await;
    let customer = desk.opens(desk.brightfield).await;
    desk.waits_for(customer, "customer", None).await;
    let first = desk.agreed_for(TUESDAY).await;
    let second = desk.agreed_for(TUESDAY).await;
    desk.at("2026-03-05T09:00:00Z");
    let query = format!("{WAITING}&limit=1");
    let (_, cursor) = page(&desk.admin, &query, None).await;
    let cursor = read_cursor(&cursor.unwrap());
    let after = async |text: &str| {
        let cursor = Some(as_cursor(text));
        pages_after(&desk.admin, WAITING, cursor).await.concat()
    };
    assert_eq!(after(&cursor).await, [second, customer]);

    let turn = desk.admin.get(&format!("/api/tickets/{customer}")).await;
    let since = turn["turn_since"].as_str().unwrap();
    let format = &time::format_description::well_known::Rfc3339;
    let since = time::OffsetDateTime::parse(since, format).unwrap();
    let since = since.unix_timestamp_nanos() / 1000;
    let before = format!("1:bench:waiting:{since}:{customer}");
    assert_eq!(after(&before).await, [first, second]);

    let parts: Vec<&str> = cursor.split(':').collect();
    let [_, _, "2026-03-05", "passed", TUESDAY, since, number] = parts[..] else {
        panic!("{cursor}")
    };
    let start_again = "The cursor is not one the list gave: read the list again from its first \
                       page, without a cursor.";
    for (day, date) in [
        ("2026-03-05", "2026-03-05"),
        ("2026-03-05", "2026-03-06"),
        ("2026-02-30", "2026-02-01"),
        ("2026-3-5", TUESDAY),
        ("2026-03-05", "-026-03-03"),
        ("2026-03-05", "infinity"),
        ("", TUESDAY),
        ("2026-03-05", ""),
        ("99999-03-05", TUESDAY),
    ] {
        let made_up = format!("2:bench:{day}:passed:{date}:{since}:{number}");
        let why = refused(&desk.admin, WAITING, Some(&as_cursor(&made_up))).await;
        assert_eq!(why, start_again, "{made_up}");
    }
    for made_up in [
        format!("1:bench:passed:{TUESDAY}:{since}:{number}"),
        format!("1:bench:2026-03-05:waiting:{since}:{number}"),
        format!("2:bench:waiting:{since}:{number}"),
        format!("2:updated:2026-03-05:{since}:{number}"),
        format!("2:bench:2026-03-05:passed:{since}:{number}"),
    ] {
        let why = refused(&desk.admin, WAITING, Some(&as_cursor(&made_up))).await;
        assert_eq!(why, start_again, "{made_up}");
    }
    // Days far off, which the database takes too.
    let all = [first, second, customer];
    for (day, date, rest) in [
        ("9999-12-31", "0000-01-01", &all[..]),
        ("9999-12-31", "9999-12-30", &all[2..]),
        ("0000-01-02", "0000-01-01", &[customer, first, second][..]),
    ] {
        let made_up = format!("2:bench:{day}:passed:{date}:{since}:{number}");
        assert_eq!(after(&made_up).await, rest, "{made_up}");
    }
}

/// The portal goes on telling the requester the date, as before it, and nothing of it having passed.
#[sqlx::test]
async fn the_portal_does_not_say_that_the_date_passed(db: PgPool) {
    let desk = Desk::new(db).await;
    testing::requester(&desk.db, desk.brightfield, ADA).await;
    let number = desk.ada_writes().await;
    desk.waits_for(number, AGREED, Some(TUESDAY)).await;
    let ada = Client::requester(&desk.db, ADA)
        .await
        .in_state(desk.state.clone());
    let reads = async || {
        let ticket = ada.get(&format!("/api/portal/tickets/{number}")).await;
        (ticket, ada.get("/api/portal/tickets").await)
    };
    let before = reads().await;
    assert_eq!(before.0["agreed_date"], TUESDAY);
    assert_eq!(before.1["tickets"][0]["agreed_date"], TUESDAY);
    for instant in ["2026-03-03T09:00:00Z", "2026-03-09T09:00:00Z"] {
        desk.at(instant);
        assert_eq!(reads().await, before, "{instant}");
    }
    assert_eq!(desk.reached(number).await, "passed");
}

/// Migration 0088 on a database whose core returned a ticket to Open by itself, as only one between
/// two releases did: that change is out of the history and of what add-ons are told, delivered or not,
/// and nobody is said to have made it. What others changed is as it was, the ticket keeps its state, is
/// read and counted, and changes again; and the product makes no change any more.
#[sqlx::test(migrations = false)]
async fn the_upgrade_gives_the_product_s_changes_to_nobody(db: PgPool) {
    let migrator = sqlx::migrate!();
    let mut migrations = migrator.iter();
    let before = migrations.find(|m| &*m.description == "the solution on every child");
    migrator.run_to(before.unwrap().version, &db).await.unwrap();
    let nora = testing::agent(&db, "nora@northgate.test").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let addon = testing::addon(&db, "watchtower").await;
    let mut tickets = Vec::new();
    for (last, delivered) in [("open", true), ("waiting", false)] {
        let id = Uuid::new_v4();
        let number: i64 = sqlx::query_scalar(
            "INSERT INTO tickets (id, origin, customer_id, title) VALUES ($1, 'agent', $2, 'VPN down')
             RETURNING number",
        )
        .bind(id)
        .bind(brightfield)
        .fetch_one(&db)
        .await
        .unwrap();
        let changes = [
            ("open", "waiting", false),
            ("waiting", "open", true),
            ("open", "waiting", false),
        ];
        let made = if last == "open" { 2 } else { 3 };
        for (old, new, by_product) in &changes[..made] {
            let waits = *new == "waiting";
            sqlx::query(
                "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state, agent_id,
                                             by_product, new_waiting_reason, new_agreed_date)
                 VALUES ($1, now(), $2, $3, $4, $5, $6, $7::text::date)",
            )
            .bind(id)
            .bind(old)
            .bind(new)
            .bind((!by_product).then_some(nora))
            .bind(by_product)
            .bind(waits.then_some(AGREED))
            .bind(waits.then_some(TUESDAY))
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "UPDATE tickets SET state = $2, waiting_reason = $3, agreed_date = $4::text::date
                 WHERE id = $1",
            )
            .bind(id)
            .bind(new)
            .bind(waits.then_some(AGREED))
            .bind(waits.then_some(TUESDAY))
            .execute(&db)
            .await
            .unwrap();
            let by = if *by_product {
                json!({"kind": "product"})
            } else {
                json!({"kind": "agent", "agent": {"id": nora, "name": "Nora"}})
            };
            let event = Uuid::new_v4();
            sqlx::query(
                "INSERT INTO events (id, kind, data) VALUES ($1, 'ticket.state_changed', $2)",
            )
            .bind(event)
            .bind(
                json!({"ticket_number": number, "old_state": old, "new_state": new,
                         "changed_by": by}),
            )
            .execute(&db)
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO event_deliveries (event_id, addon_id, delivered_at)
                 VALUES ($1, $2, CASE WHEN $3 THEN now() END)",
            )
            .bind(event)
            .bind(addon.id)
            .bind(delivered)
            .execute(&db)
            .await
            .unwrap();
        }
        tickets.push((number, last, made - 1));
    }
    migrator.run(&db).await.unwrap();

    let kinds: Vec<_> = testing::state_changes(&db)
        .await
        .iter()
        .map(|change| change["changed_by"]["kind"].clone())
        .collect();
    assert_eq!(kinds, [json!("agent"), json!("agent"), json!("agent")]);
    let admin = Client::new(&db).await;
    for (number, state, changes) in tickets {
        let uri = format!("/api/tickets/{number}");
        assert_eq!(admin.get(&uri).await["state"], state);
        let history = admin.get(&format!("{uri}/history")).await;
        let history = history.as_array().unwrap();
        assert_eq!(history.len(), changes);
        for change in history {
            assert_eq!(change["change"]["new"], "waiting");
            assert_eq!(change["made_by"]["agent"]["id"], json!(nora));
        }
        // Its next change follows, whatever its history says last.
        admin.moves(number, "resolved").await;
        admin.moves(number, "open").await;
        assert_eq!(admin.get(&uri).await["state"], "open");
    }
    for tab in ["overview", "times", "sla", "customers", "team"] {
        admin
            .get(&format!("/api/statistics/{tab}?period=30d"))
            .await;
    }
    let (status, _, file) = admin.download("/api/statistics/export?period=30d").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!file.is_empty());
    assert_eq!(rows(&admin, WHOLE, None).await.0.len(), 2);
    for refused in [
        "INSERT INTO events (id, kind, data) VALUES (gen_random_uuid(), 'ticket.state_changed',
         '{\"ticket_number\": 1, \"old_state\": \"waiting\", \"new_state\": \"open\",
           \"changed_by\": {\"kind\": \"product\"}}')",
        "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state)
         SELECT id, now(), 'waiting', 'open' FROM tickets LIMIT 1",
        "DELETE FROM ticket_history",
    ] {
        assert!(sqlx::raw_sql(refused).execute(&db).await.is_err());
    }
}
