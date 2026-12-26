//! The permission to see the figures of other agents, and the ready-made role that holds it
//! (docs/domain-rules.md, "Agents and roles"; ADR 0021).

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::migrate::Migrator;

use super::Client;

const SEE_FIGURES: &str = "agents.view_figures";

/// What the ready-made Agent role starts with, and the permission to see the figures of other
/// agents.
const SUPERVISOR: [&str; 7] = [
    "tickets.work",
    "tickets.reply",
    "tickets.open",
    "tickets.assign",
    "tickets.move",
    "inbox.triage",
    SEE_FIGURES,
];

/// Every role as `(name, default, permissions)`, in the order of the list.
async fn roles(api: &Client) -> Vec<(String, bool, Value)> {
    let roles = api.get("/api/admin/roles").await;
    roles
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["name"].as_str().unwrap().to_owned(),
                r["default"].as_bool().unwrap(),
                r["permissions"].clone(),
            )
        })
        .collect()
}

fn role(name: &str, default: bool, permissions: &[&str]) -> (String, bool, Value) {
    (name.to_owned(), default, json!(permissions))
}

/// The database as the release before the Supervisor role left it, and the migrations to go on with.
async fn before_the_upgrade(db: &PgPool) -> Migrator {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "supervisor role")
        .unwrap()
        .version;
    migrator.run_to(this - 1, db).await.unwrap();
    migrator
}

#[sqlx::test]
async fn a_new_help_desk_has_the_supervisor_role(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(
        roles(&admin).await,
        [
            role("Administrator", false, &[]),
            role("Agent", true, &SUPERVISOR[..6]),
            role("Supervisor", false, &SUPERVISOR),
        ]
    );
}

#[sqlx::test]
async fn the_permission_is_one_a_role_can_hold_and_the_administrator_has_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let all = admin.get("/api/admin/permissions").await;
    assert!(all.as_array().unwrap().contains(&json!(SEE_FIGURES)));
    let me = admin.get("/api/session").await;
    assert!(
        me["permissions"]
            .as_array()
            .unwrap()
            .contains(&json!(SEE_FIGURES))
    );
}

/// The roles there before keep what they held and no more, one that held every permission of then
/// included.
#[sqlx::test(migrations = false)]
async fn the_upgrade_makes_the_role_and_gives_the_permission_to_no_other(db: PgPool) {
    let everything = [
        "tickets.work",
        "tickets.reply",
        "tickets.open",
        "tickets.assign",
        "tickets.move",
        "inbox.triage",
        "customers.manage",
        "catalog.manage",
        "topics.manage",
        "slas.manage",
        "agents.manage",
        "roles.manage",
        "addons.manage",
        "mail.view",
        "assets.remote_control",
    ];
    let migrator = before_the_upgrade(&db).await;
    sqlx::query(
        "INSERT INTO roles (id, name, permissions) VALUES (gen_random_uuid(), 'Everything', $1)",
    )
    .bind(everything)
    .execute(&db)
    .await
    .unwrap();
    migrator.run(&db).await.unwrap();

    let admin = Client::new(&db).await;
    assert_eq!(
        roles(&admin).await,
        [
            role("Administrator", false, &[]),
            role("Agent", true, &SUPERVISOR[..6]),
            role("Everything", false, &everything),
            role("Supervisor", false, &SUPERVISOR),
        ]
    );
}

/// Supervisor holds what the ready-made Agent role starts with, whatever became of that role.
#[sqlx::test(migrations = false)]
async fn the_upgrade_makes_the_same_role_where_agent_was_renamed_and_changed(db: PgPool) {
    let migrator = before_the_upgrade(&db).await;
    sqlx::query(
        "UPDATE roles SET name = 'First line', permissions = '{tickets.work,mail.view}'
         WHERE name = 'Agent'",
    )
    .execute(&db)
    .await
    .unwrap();
    migrator.run(&db).await.unwrap();

    let admin = Client::new(&db).await;
    assert_eq!(
        roles(&admin).await,
        [
            role("Administrator", false, &[]),
            role("First line", true, &["tickets.work", "mail.view"]),
            role("Supervisor", false, &SUPERVISOR),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn the_upgrade_makes_the_same_role_where_agent_was_removed(db: PgPool) {
    let migrator = before_the_upgrade(&db).await;
    for change in [
        "DELETE FROM roles WHERE name = 'Agent'",
        "INSERT INTO roles (id, name, is_default) VALUES (gen_random_uuid(), 'Reader', true)",
    ] {
        sqlx::query(change).execute(&db).await.unwrap();
    }
    migrator.run(&db).await.unwrap();

    let admin = Client::new(&db).await;
    assert_eq!(
        roles(&admin).await,
        [
            role("Administrator", false, &[]),
            role("Reader", true, &[]),
            role("Supervisor", false, &SUPERVISOR),
        ]
    );
}

/// Two names that differ only in case are the same name, as everywhere for roles.
#[sqlx::test(migrations = false)]
async fn the_upgrade_leaves_a_role_of_that_name_as_it_is(db: PgPool) {
    let migrator = before_the_upgrade(&db).await;
    sqlx::query(
        "INSERT INTO roles (id, name, permissions)
         VALUES (gen_random_uuid(), 'SUPERVISOR', '{customers.manage,mail.view}')",
    )
    .execute(&db)
    .await
    .unwrap();
    migrator.run(&db).await.unwrap();

    let admin = Client::new(&db).await;
    assert_eq!(
        roles(&admin).await,
        [
            role("Administrator", false, &[]),
            role("Agent", true, &SUPERVISOR[..6]),
            role("SUPERVISOR", false, &["customers.manage", "mail.view"]),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn the_supervisor_role_is_changed_renamed_and_removed_like_any_other(db: PgPool) {
    crate::migrations::apply(&db).await.unwrap();
    let admin = Client::new(&db).await;
    let listed = admin.get("/api/admin/roles").await;
    let supervisor = listed
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "Supervisor")
        .unwrap();
    let uri = format!("/api/admin/roles/{}", supervisor["id"].as_str().unwrap());

    let (status, body) = admin
        .call(
            "PUT",
            &uri,
            Some(json!({"name": "Team lead", "permissions": ["tickets.work", SEE_FIGURES]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let agent = role("Agent", true, &SUPERVISOR[..6]);
    assert_eq!(
        roles(&admin).await[1..],
        [
            agent.clone(),
            role("Team lead", false, &["tickets.work", SEE_FIGURES]),
        ]
    );

    let (status, body) = admin.call("DELETE", &uri, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    // The next start does not make it again.
    crate::migrations::apply(&db).await.unwrap();
    assert_eq!(roles(&admin).await[1..], [agent]);
}
