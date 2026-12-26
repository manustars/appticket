//! Figures per agent (docs/domain-rules.md, "Statistics"; ADR 0021): off until an agent who manages
//! roles and has access to all customers turns them on, with the acknowledgement; who reads whether
//! they are on, and who reads the record of who turned them on and off, and when.
//!
//! The test clock starts on Monday 2 March 2026 at 09:00 in UTC.

use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, agent_with, before_the_upgrade, crossed};
use crate::advisory_locks::FIGURES_PER_AGENT;
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::http::AppState;
use crate::roles::Permission;
use crate::testing;

const DONE: StatusCode = StatusCode::NO_CONTENT;
const FIGURES: &str = "/api/figures-per-agent";
const RECORD: &str = "/api/figures-per-agent/record";

fn turn_on() -> Value {
    json!({"on": true, "acknowledged": true})
}

fn turn_off() -> Value {
    json!({"on": false})
}

fn off() -> Value {
    json!({"on": false, "since": null})
}

fn on_since(instant: &str) -> Value {
    json!({"on": true, "since": instant})
}

/// A core on the test clock.
fn core(db: &PgPool) -> AppState {
    AppState {
        clock: Clock::test(),
        ..AppState::for_tests(db)
    }
}

/// The record as `(on, at, who)`, in the order it is read in.
async fn record(agent: &Client) -> Vec<(bool, String, String)> {
    let record = agent.get(RECORD).await;
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    record
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["on"].as_bool().unwrap(),
                text(&s["at"]),
                text(&s["agent_name"]),
            )
        })
        .collect()
}

fn switch(on: bool, at: &str, who: &str) -> (bool, String, String) {
    (on, at.to_owned(), who.to_owned())
}

#[sqlx::test]
async fn a_new_help_desk_has_them_off(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(admin.get(FIGURES).await, off());
    assert_eq!(record(&admin).await, []);
}

#[sqlx::test(migrations = false)]
async fn they_are_off_after_the_upgrade(db: PgPool) {
    let migrator = before_the_upgrade(&db, "figures per agent").await;
    // Someone who could see every figure was there already.
    let admin = Client::new(&db).await;
    migrator.run(&db).await.unwrap();
    assert_eq!(admin.get(FIGURES).await, off());
    assert_eq!(record(&admin).await, []);
}

/// Whoever manages roles with access to all customers turns them on and off, without being an
/// Administrator, and every time is recorded with who and when, the latest first. Every agent reads
/// whether they are on and since when, and nothing of who.
#[sqlx::test]
async fn each_time_they_are_turned_on_or_off_is_recorded(db: PgPool) {
    let state = core(&db);
    let brightfield = testing::customer(&db, "Brightfield").await;
    let admin = Client::new(&db).await.in_state(state.clone());
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageRoles],
        &CustomerAccess::All,
    )
    .await
    .in_state(state.clone());
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await
    .in_state(state.clone());

    ines.does("PUT", FIGURES, turn_on(), DONE).await;
    assert_eq!(lena.get(FIGURES).await, on_since("2026-03-02T09:00:00Z"));

    state.clock.advance(Duration::from_secs(3600));
    admin.does("PUT", FIGURES, turn_off(), DONE).await;
    assert_eq!(lena.get(FIGURES).await, off());

    state.clock.advance(Duration::from_secs(3600));
    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    assert_eq!(lena.get(FIGURES).await, on_since("2026-03-02T11:00:00Z"));

    let kept = [
        switch(true, "2026-03-02T11:00:00Z", "marco"),
        switch(false, "2026-03-02T10:00:00Z", "marco"),
        switch(true, "2026-03-02T09:00:00Z", "ines"),
    ];
    assert_eq!(record(&ines).await, kept);

    // Nor does anything else write over it, the database itself refusing.
    for change in [
        "UPDATE figures_per_agent_switches SET turned_on = false",
        "DELETE FROM figures_per_agent_switches",
        "TRUNCATE figures_per_agent_switches",
    ] {
        let why = sqlx::query(change).execute(&db).await.unwrap_err();
        let why = why.as_database_error().unwrap().message().to_owned();
        assert_eq!(
            why,
            "the record of figures per agent is never changed or deleted"
        );
    }

    // Who left since is still named.
    let deactivate = format!("/api/admin/agents/{}/deactivate", ines.agent);
    let (status, body) = admin.call("POST", &deactivate, None).await;
    assert!(status.is_success(), "{body}");
    assert_eq!(record(&admin).await, kept);
}

/// The request says that whoever turns them on read the notice: without it they stay off and
/// nothing is recorded. Turning them off asks for nothing.
#[sqlx::test]
async fn turning_them_on_needs_the_acknowledgement(db: PgPool) {
    let admin = Client::new(&db).await;
    for request in [
        json!({"on": true}),
        json!({"on": true, "acknowledged": false}),
    ] {
        let refused = admin
            .does("PUT", FIGURES, request, StatusCode::CONFLICT)
            .await;
        assert_eq!(
            refused["error"],
            "Turning figures per agent on needs acknowledged to be true: it says that you know \
             that laws on monitoring workers may apply and that the help desk must check its own \
             obligations."
        );
    }
    assert_eq!(admin.get(FIGURES).await, off());
    assert_eq!(record(&admin).await, []);
}

/// Neither who sees the figures of other agents, nor who manages agents, nor who manages roles for
/// some customers only turns them on or off, or reads the record.
#[sqlx::test]
async fn who_does_not_manage_roles_for_all_customers_is_refused(db: PgPool) {
    let state = core(&db);
    let brightfield = testing::customer(&db, "Brightfield").await;
    let admin = Client::new(&db).await.in_state(state.clone());
    let others: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|p| *p != Permission::ManageRoles)
        .collect();
    let bo = agent_with(&db, "bo@northgate.test", &others, &CustomerAccess::All).await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let refused = async || {
        for agent in [&bo, &lena] {
            for (method, uri, body) in [
                ("PUT", FIGURES, Some(turn_on())),
                ("PUT", FIGURES, Some(turn_off())),
                ("GET", RECORD, None),
            ] {
                let (status, json) = agent.call(method, uri, body).await;
                assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}: {json}");
            }
        }
    };

    refused().await;
    assert_eq!(admin.get(FIGURES).await, off());

    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    refused().await;
    assert_eq!(bo.get(FIGURES).await, on_since("2026-03-02T09:00:00Z"));
    assert_eq!(record(&admin).await.len(), 1);
}

/// Turned on when they are on, or off when they are off, they stay as they are, since when they
/// were, and the record says only who did change them.
#[sqlx::test]
async fn asking_for_what_is_already_so_changes_and_records_nothing(db: PgPool) {
    let state = core(&db);
    let admin = Client::new(&db).await.in_state(state.clone());
    admin.does("PUT", FIGURES, turn_off(), DONE).await;
    assert_eq!(record(&admin).await, []);

    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    state.clock.advance(Duration::from_secs(3600));
    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    assert_eq!(admin.get(FIGURES).await, on_since("2026-03-02T09:00:00Z"));
    assert_eq!(
        record(&admin).await,
        [switch(true, "2026-03-02T09:00:00Z", "marco")]
    );
}

/// The server's clock corrected back between two switches does not put the later one before the
/// other: it has the same instant, and they are on since then.
#[sqlx::test]
async fn the_record_s_instants_never_go_back(db: PgPool) {
    let state = core(&db);
    let admin = Client::new(&db).await.in_state(state.clone());
    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    state.clock.advance(Duration::from_secs(3600));
    admin.does("PUT", FIGURES, turn_off(), DONE).await;
    state.clock.set_back(Duration::from_secs(240));
    admin.does("PUT", FIGURES, turn_on(), DONE).await;
    assert_eq!(admin.get(FIGURES).await, on_since("2026-03-02T10:00:00Z"));
    assert_eq!(
        record(&admin).await,
        [
            switch(true, "2026-03-02T10:00:00Z", "marco"),
            switch(false, "2026-03-02T10:00:00Z", "marco"),
            switch(true, "2026-03-02T09:00:00Z", "marco"),
        ]
    );
}

/// Two agents who turn them on at the same moment are both answered that they are on, and the
/// record names the one who did it.
#[sqlx::test]
async fn turned_on_twice_at_the_same_moment_they_are_recorded_once(db: PgPool) {
    let state = core(&db);
    let admin = Client::new(&db).await.in_state(state.clone());
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageRoles],
        &CustomerAccess::All,
    )
    .await
    .in_state(state);
    let mut holder = db.begin().await.unwrap();
    crate::advisory_locks::take_the_turn(&mut holder, FIGURES_PER_AGENT)
        .await
        .unwrap();
    let (one, other, ()) = tokio::join!(
        admin.call("PUT", FIGURES, Some(turn_on())),
        async {
            assert!(testing::some_statement_waits_for_a_lock(&db).await);
            ines.call("PUT", FIGURES, Some(turn_on())).await
        },
        async {
            assert!(testing::statements_wait_for_locks(&db, 2).await);
            holder.commit().await.unwrap();
        },
    );
    assert_eq!((one.0, other.0), (DONE, DONE), "{one:?} {other:?}");
    assert_eq!(
        record(&admin).await,
        [switch(true, "2026-03-02T09:00:00Z", "marco")]
    );
}

/// An agent whose access is narrowed while their request waits for them no longer turns them on.
#[sqlx::test]
async fn an_agent_narrowed_meanwhile_does_not_turn_them_on(db: PgPool) {
    let admin = Client::new(&db).await;
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageRoles],
        &CustomerAccess::All,
    )
    .await;
    let access = format!("/api/admin/agents/{}/customer-access", ines.agent);
    let (narrowed, asked) = crossed(
        &db,
        ("SELECT 1 FROM agents WHERE id = $1 FOR UPDATE", ines.agent),
        true,
        admin.call(
            "PUT",
            &access,
            Some(json!({"kind": "list", "customer_ids": []})),
        ),
        ines.call("PUT", FIGURES, Some(turn_on())),
    )
    .await;
    assert_eq!(narrowed.0, StatusCode::OK, "{}", narrowed.1);
    assert_eq!(asked.0, StatusCode::FORBIDDEN, "{}", asked.1);
    assert_eq!(admin.get(FIGURES).await, off());
}

/// Nor does one deactivated while their request waits for them, who is no longer signed in.
#[sqlx::test]
async fn an_agent_deactivated_meanwhile_does_not_turn_them_on(db: PgPool) {
    let admin = Client::new(&db).await;
    let ines = agent_with(
        &db,
        "ines@northgate.test",
        &[Permission::ManageRoles],
        &CustomerAccess::All,
    )
    .await;
    let deactivate = format!("/api/admin/agents/{}/deactivate", ines.agent);
    let (deactivated, asked) = crossed(
        &db,
        ("SELECT 1 FROM agents WHERE id = $1 FOR UPDATE", ines.agent),
        true,
        admin.call("POST", &deactivate, None),
        ines.call("PUT", FIGURES, Some(turn_on())),
    )
    .await;
    assert!(deactivated.0.is_success(), "{}", deactivated.1);
    assert_eq!(asked.0, StatusCode::UNAUTHORIZED, "{}", asked.1);
    assert_eq!(admin.get(FIGURES).await, off());
    assert_eq!(record(&admin).await, []);
}
