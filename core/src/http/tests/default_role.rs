//! Making a role the default for new agents is a way of giving it: it needs every permission the
//! role has (docs/domain-rules.md).

use axum::http::StatusCode;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, role_with};
use crate::roles::Permission;

async fn make_default(api: &Client, role: Uuid) -> (StatusCode, Value) {
    api.call("POST", &format!("/api/admin/roles/{role}/default"), None)
        .await
}

/// The names of the roles listed as the default: always one.
async fn default_roles(api: &Client) -> Vec<String> {
    let roles = api.get("/api/admin/roles").await;
    roles
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["default"] == true)
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect()
}

async fn administrator_role(api: &Client) -> Uuid {
    let roles = api.get("/api/admin/roles").await;
    let administrator = roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["administrator"] == true);
    administrator.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap()
}

#[sqlx::test]
async fn an_agent_does_not_make_the_default_a_role_with_a_permission_theirs_lacks(db: PgPool) {
    let managers = role_with(
        &db,
        "Role managers",
        &[Permission::ManageRoles, Permission::SortInbox],
    )
    .await;
    let rosa = Client::with_role(&db, "rosa@northgate.test", managers).await;
    // One permission in common, one that Rosa's role lacks.
    let front_desk = role_with(
        &db,
        "Front desk",
        &[Permission::SortInbox, Permission::Reply],
    )
    .await;

    let (status, body) = make_default(&rosa, front_desk).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"],
        "You can only choose a default role with permissions your own role has."
    );
    assert_eq!(default_roles(&rosa).await, ["Agent"]);
}

#[sqlx::test]
async fn an_agent_makes_the_default_a_role_whose_permissions_theirs_has(db: PgPool) {
    let managers = role_with(
        &db,
        "Role managers",
        &[Permission::ManageRoles, Permission::SortInbox],
    )
    .await;
    let rosa = Client::with_role(&db, "rosa@northgate.test", managers).await;
    let sorters = role_with(&db, "Sorters", &[Permission::SortInbox]).await;

    // The default until now, Agent, has permissions Rosa's role lacks: only the new one counts.
    for (role, name) in [(sorters, "Sorters"), (managers, "Role managers")] {
        let (status, body) = make_default(&rosa, role).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        assert_eq!(default_roles(&rosa).await, [name]);
    }
}

#[sqlx::test]
async fn an_administrator_makes_any_role_but_the_administrator_the_default(db: PgPool) {
    let admin = Client::new(&db).await;
    let everything = role_with(&db, "Everything", &Permission::ALL).await;
    let (status, body) = make_default(&admin, everything).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(default_roles(&admin).await, ["Everything"]);

    // Nobody does it, whatever their role has, and everyone reads the same reason.
    let rosa = Client::with_role(&db, "rosa@northgate.test", everything).await;
    let administrator = administrator_role(&admin).await;
    for api in [&admin, &rosa] {
        let (status, body) = make_default(api, administrator).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(
            body["error"],
            "The Administrator role cannot be the default for new agents."
        );
        assert_eq!(default_roles(&admin).await, ["Everything"]);
    }
}

/// `hd role default` is not limited by roles.
#[sqlx::test]
async fn the_command_line_makes_any_role_but_the_administrator_the_default(db: PgPool) {
    let admin = Client::new(&db).await;
    role_with(&db, "Everything", &Permission::ALL).await;
    let default = |name: &str| crate::cli::RoleCommand::Default { name: name.into() };

    crate::cli::role(&db, default("everything")).await.unwrap();
    assert_eq!(default_roles(&admin).await, ["Everything"]);
    assert!(
        crate::cli::role(&db, default("Administrator"))
            .await
            .is_err()
    );
    assert_eq!(default_roles(&admin).await, ["Everything"]);
}
