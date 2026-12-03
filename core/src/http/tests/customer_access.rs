//! Customer access (ADR 0012): set on the agent by an agent with access to all customers who
//! manages agents, listed with the agents, and read with the session on every request.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::{Grant, Permission};
use crate::testing;

/// The customer access of `agent` in the list of agents.
async fn listed_access(api: &Client, agent: Uuid) -> Value {
    let agents = api.get("/api/admin/agents").await;
    agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == agent.to_string())
        .unwrap_or_else(|| panic!("{agent} is not listed: {agents}"))["customer_access"]
        .clone()
}

async fn set_access(api: &Client, agent: Uuid, access: Value) -> (StatusCode, Value) {
    api.call(
        "PUT",
        &format!("/api/admin/agents/{agent}/customer-access"),
        Some(access),
    )
    .await
}

/// An agent with the default role, added as the command line adds one.
async fn agent_named(db: &PgPool, email: &str, name: &str) -> Uuid {
    crate::agents::add(db, &Grant::command_line(), email, name, None, None)
        .await
        .unwrap()
        .id
}

#[sqlx::test]
async fn an_agent_is_given_a_list_of_customers_and_the_list_of_agents_shows_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));

    let (status, body) = set_access(
        &admin,
        bo,
        json!({"kind": "list", "customer_ids": [oakmont, brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        listed_access(&admin, bo).await,
        json!({"kind": "list", "customers": [
            {"id": brightfield, "name": "Brightfield", "is_help_desk": false},
            {"id": oakmont, "name": "Oakmont", "is_help_desk": false},
        ]})
    );

    let (status, body) = set_access(
        &admin,
        bo,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        listed_access(&admin, bo).await["customers"],
        json!([{"id": brightfield, "name": "Brightfield", "is_help_desk": false}])
    );

    let (status, body) = set_access(&admin, bo, json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));
}

/// The session's description says whether the agent is limited and to which customers, and a
/// change applies from the agent's next request, on the same session.
#[sqlx::test]
async fn a_change_applies_from_the_next_request_without_signing_in_again(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::customer(&db, "Oakmont").await;
    let managers = role_with(&db, "Agent managers", &[Permission::ManageAgents]).await;
    let lena = Client::with_access(
        &db,
        "lena@northgate.test",
        managers,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    assert_eq!(
        lena.get("/api/session").await["customer_access"],
        json!({"kind": "list", "customers": [
            {"id": brightfield, "name": "Brightfield", "is_help_desk": false}
        ]})
    );
    let (status, body) = lena.call("GET", "/api/admin/agents", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"],
        "Only an agent with access to all customers can manage agents."
    );

    let (status, body) = set_access(&admin, lena.agent, json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        lena.get("/api/session").await["customer_access"],
        json!({"kind": "all"})
    );
    lena.get("/api/admin/agents").await;

    let (status, body) = set_access(
        &admin,
        lena.agent,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, _) = lena.call("GET", "/api/admin/agents", None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

async fn role_id(api: &Client, administrator: bool) -> Value {
    let roles = api.get("/api/admin/roles").await;
    roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["administrator"] == administrator && (administrator || r["default"] == true))
        .unwrap()["id"]
        .clone()
}

/// The Administrator always has access to all customers: a list is refused for them, and giving
/// the Administrator role to a limited agent gives them access to all customers, through the API
/// and through the command line.
#[sqlx::test]
async fn the_administrator_always_has_access_to_all_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = agent_named(&db, "ada@northgate.test", "Ada").await;
    let administrator = role_id(&admin, true).await;
    let (status, body) = admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{ada}/role"),
            Some(json!({"role_id": administrator})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    let (status, body) = set_access(
        &admin,
        ada,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["error"],
        "An Administrator always has access to all customers: give them another role first."
    );
    assert_eq!(listed_access(&admin, ada).await, json!({"kind": "all"}));
    let (status, body) = set_access(&admin, ada, json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    // Given the Administrator role, a limited agent gets access to all customers.
    let limited = json!({"kind": "list", "customer_ids": [brightfield]});
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    let (status, body) = set_access(&admin, bo, limited.clone()).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{bo}/role"),
            Some(json!({"role_id": administrator})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));

    let cy = agent_named(&db, "cy@northgate.test", "Cy").await;
    let (status, body) = set_access(&admin, cy, limited).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    crate::cli::agent(
        &db,
        crate::cli::AgentCommand::SetRole {
            email: "cy@northgate.test".into(),
            role: "Administrator".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(listed_access(&admin, cy).await, json!({"kind": "all"}));
}

/// Only an Administrator acts on an Administrator, and nobody changes their own customer access.
#[sqlx::test]
async fn the_rules_for_acting_on_an_agent_apply_to_their_customer_access(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let managers = role_with(
        &db,
        "Agent managers",
        &[Permission::ManageAgents, Permission::WorkTickets],
    )
    .await;
    let max = Client::with_role(&db, "max@northgate.test", managers).await;
    let limited = json!({"kind": "list", "customer_ids": [brightfield]});

    let (status, body) = set_access(&max, admin.agent, json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        body["error"],
        "Only an Administrator can change the customer access of this agent."
    );
    // The default role also allows replying, which Max's does not.
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    let (status, body) = set_access(&max, bo, limited.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    let (status, body) = set_access(&max, max.agent, limited.clone()).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["error"],
        "You cannot change your own customer access: another agent who manages agents can."
    );
    let (status, body) = set_access(&admin, max.agent, limited).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, body) = set_access(&admin, Uuid::new_v4(), json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
}

/// The list holds customers that exist, each once, offboarded ones included; an empty list is
/// access to no customer.
#[sqlx::test]
async fn the_list_holds_existing_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;

    let (status, body) = set_access(
        &admin,
        bo,
        json!({"kind": "list", "customer_ids": [brightfield, Uuid::new_v4()]}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(body["error"], "Customer not found.");
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));

    let (status, body) = admin
        .call("POST", &format!("/api/customers/{oakmont}/offboard"), None)
        .await;
    assert!(status.is_success(), "{body}");
    let (status, body) = set_access(
        &admin,
        bo,
        json!({"kind": "list", "customer_ids": [oakmont, brightfield, oakmont]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let customers = &listed_access(&admin, bo).await["customers"];
    assert_eq!(customers.as_array().unwrap().len(), 2, "{customers}");

    let (status, body) = set_access(&admin, bo, json!({"kind": "list", "customer_ids": []})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        listed_access(&admin, bo).await,
        json!({"kind": "list", "customers": []})
    );
}

/// Every way an agent is made gives them access to all customers, so that a help desk that limits
/// nobody sees no change: the agent API, the command line and a first sign-in through the
/// identity provider.
#[sqlx::test]
async fn every_new_agent_has_access_to_all_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(
        admin.get("/api/session").await["customer_access"],
        json!({"kind": "all"})
    );
    let (status, added) = admin
        .call(
            "POST",
            "/api/admin/agents",
            Some(json!({"email": "nina@northgate.test", "name": "Nina"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let nina: Uuid = added["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(listed_access(&admin, nina).await, json!({"kind": "all"}));

    crate::cli::agent(
        &db,
        crate::cli::AgentCommand::Add {
            email: "omar@northgate.test".into(),
            name: "Omar".into(),
            role: None,
            password: crate::secret::AgentPassword::given("omar's password"),
        },
    )
    .await
    .unwrap();
    let omar = crate::agents::id_by_email(&db, "omar@northgate.test")
        .await
        .unwrap();
    assert_eq!(listed_access(&admin, omar).await, json!({"kind": "all"}));

    let vera = crate::identities::Identity {
        issuer: "https://login.example.com/realms/staff".to_owned(),
        subject: "sub-vera".to_owned(),
        email: Some("vera.lind@example.com".to_owned()),
        email_verified: true,
        name: Some("Vera Lind".to_owned()),
        authorized_group: crate::identities::AuthorizedGroup::Member,
    };
    let signed_in = crate::identities::sign_in(&db, &vera, time::Duration::hours(12))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        listed_access(&admin, signed_in.agent).await,
        json!({"kind": "all"})
    );
    let vera = Client {
        cookie: format!("{}={}", crate::auth::SESSION_COOKIE, signed_in.token),
        ..Client::anonymous(admin.state.clone())
    };
    assert_eq!(
        vera.get("/api/session").await["customer_access"],
        json!({"kind": "all"})
    );
}

/// Managing agents and roles needs access to all customers, whatever the role allows: a limited
/// agent is refused on every endpoint of agents and roles, so that nobody widens their own access
/// or anyone else's. A new endpoint there without the check fails here.
#[sqlx::test]
async fn a_limited_agent_is_refused_on_every_endpoint_of_agents_and_roles(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let everything = role_with(&db, "Everything", &Permission::ALL).await;
    let lena = Client::with_access(
        &db,
        "lena@northgate.test",
        everything,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    let default_role = role_id(&admin, false).await;
    let default_role = default_role.as_str().unwrap();

    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let mut refused = Vec::new();
    for (path, operations) in spec["paths"].as_object().unwrap() {
        if !(path.starts_with("/api/admin/agents") || path.starts_with("/api/admin/roles")) {
            continue;
        }
        let id = if path.starts_with("/api/admin/agents") {
            bo.to_string()
        } else {
            default_role.to_owned()
        };
        let uri = path.replace("{id}", &id);
        for (method, operation) in operations.as_object().unwrap() {
            let body = operation
                .pointer("/requestBody/content/application~1json/schema")
                .map(|schema| super::sample(&spec, schema));
            let method = method.to_uppercase();
            let (status, json) = lena.call(&method, &uri, body).await;
            assert_eq!(
                (status, &json["error"]),
                (
                    StatusCode::FORBIDDEN,
                    &json!(if path.starts_with("/api/admin/agents") {
                        "Only an agent with access to all customers can manage agents."
                    } else if method == "GET" {
                        "Only an agent with access to all customers can manage agents and roles."
                    } else {
                        "Only an agent with access to all customers can manage roles."
                    })
                ),
                "{method} {uri}"
            );
            refused.push(format!("{method} {path}"));
        }
    }
    refused.sort();
    assert_eq!(
        refused,
        [
            "DELETE /api/admin/agents/{id}/identity",
            "DELETE /api/admin/agents/{id}/password",
            "DELETE /api/admin/roles/{id}",
            "GET /api/admin/agents",
            "GET /api/admin/agents/default-customer-access",
            "GET /api/admin/roles",
            "POST /api/admin/agents",
            "POST /api/admin/agents/{id}/deactivate",
            "POST /api/admin/agents/{id}/password",
            "POST /api/admin/agents/{id}/reactivate",
            "POST /api/admin/roles",
            "POST /api/admin/roles/{id}/default",
            "PUT /api/admin/agents/default-customer-access",
            "PUT /api/admin/agents/{id}",
            "PUT /api/admin/agents/{id}/customer-access",
            "PUT /api/admin/agents/{id}/role",
            "PUT /api/admin/roles/{id}",
        ]
    );
    // Nothing changed.
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));
    assert_eq!(listed_access(&admin, lena.agent).await["kind"], "list");
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "all"}));

    // The product's list of permissions, and the directory of agents to assign tickets to, are
    // not managing agents or roles.
    lena.get("/api/admin/permissions").await;
    let directory = lena.get("/api/agents").await;
    assert!(
        directory
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == bo.to_string())
    );

    // The same role with access to all customers manages agents and roles as before.
    let ines = Client::with_role(&db, "ines@northgate.test", everything).await;
    ines.get("/api/admin/agents").await;
    ines.get("/api/admin/roles").await;
    let (status, body) = set_access(
        &ines,
        bo,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// The database keeps the Administrator with access to all customers, and a list only for an
/// agent without it, whatever writes to it.
#[sqlx::test]
async fn the_database_keeps_the_administrator_with_access_to_all_customers(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let link = |agent: Uuid| {
        sqlx::query("INSERT INTO agent_customers (agent_id, customer_id) VALUES ($1, $2)")
            .bind(agent)
            .bind(brightfield)
            .execute(&db)
    };
    assert!(link(admin.agent).await.is_err());
    let limit = sqlx::query("UPDATE agents SET all_customers = false WHERE id = $1")
        .bind(admin.agent)
        .execute(&db)
        .await;
    assert!(limit.is_err());

    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    assert!(link(bo).await.is_err(), "a list beside all customers");
    sqlx::query("UPDATE agents SET all_customers = false WHERE id = $1")
        .bind(bo)
        .execute(&db)
        .await
        .unwrap();
    link(bo).await.unwrap();
    let promoted = sqlx::query(
        "UPDATE agents SET role_id = (SELECT id FROM roles WHERE is_administrator) WHERE id = $1",
    )
    .bind(bo)
    .execute(&db)
    .await;
    assert!(promoted.is_err());
    sqlx::query("UPDATE agents SET all_customers = true WHERE id = $1")
        .bind(bo)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(listed_access(&admin, bo).await, json!({"kind": "all"}));
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_customers")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

const DEFAULT_ACCESS: &str = "/api/admin/agents/default-customer-access";

async fn set_default_access(api: &Client, access: Value) -> (StatusCode, Value) {
    api.call("PUT", DEFAULT_ACCESS, Some(access)).await
}

/// The installation's default customer access, the one new agents get, is all customers until an
/// agent who manages agents sets it to none, and back.
#[sqlx::test]
async fn the_default_customer_access_is_all_customers_unless_set_otherwise(db: PgPool) {
    let admin = Client::new(&db).await;
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "all"}));

    let (status, body) = set_default_access(&admin, json!({"kind": "none"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "none"}));

    // A list is given to an agent, not to every new agent.
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (status, body) = set_default_access(
        &admin,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert!(status.is_client_error(), "{status}: {body}");
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "none"}));

    let (status, body) = set_default_access(&admin, json!({"kind": "all"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "all"}));
}

/// Reading and setting the default needs managing agents, beside access to all customers (which
/// `a_limited_agent_is_refused_on_every_endpoint_of_agents_and_roles` covers): managing roles,
/// which sets the default role, is not enough.
#[sqlx::test]
async fn reading_and_setting_the_default_customer_access_needs_managing_agents(db: PgPool) {
    let admin = Client::new(&db).await;
    let all_but_agents: Vec<Permission> = Permission::ALL
        .into_iter()
        .filter(|p| *p != Permission::ManageAgents)
        .collect();
    let role = role_with(&db, "All but agents", &all_but_agents).await;
    let rosa = Client::with_role(&db, "rosa@northgate.test", role).await;

    let refused = json!("Your role does not allow managing agents.");
    let (status, body) = rosa.call("GET", DEFAULT_ACCESS, None).await;
    assert_eq!((status, &body["error"]), (StatusCode::FORBIDDEN, &refused));
    let (status, body) = set_default_access(&rosa, json!({"kind": "none"})).await;
    assert_eq!((status, &body["error"]), (StatusCode::FORBIDDEN, &refused));
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "all"}));

    let managers = role_with(&db, "Agent managers", &[Permission::ManageAgents]).await;
    let max = Client::with_role(&db, "max@northgate.test", managers).await;
    let (status, body) = set_default_access(&max, json!({"kind": "none"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(max.get(DEFAULT_ACCESS).await, json!({"kind": "none"}));
}

/// With the default set to none, every way an agent is made gives them access to no customer: the
/// agent API, the command line and a first sign-in through the identity provider. Such an agent
/// sees no customer until given some; the agents there already keep their access.
#[sqlx::test]
async fn with_the_default_none_a_new_agent_sees_no_customer_until_given_some(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let brightfield_ticket =
        testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    testing::ticket(&db, oakmont, None, "<two@oakmont.test>").await;
    let bo = agent_named(&db, "bo@northgate.test", "Bo").await;
    let (status, body) = set_default_access(&admin, json!({"kind": "none"})).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let none = json!({"kind": "list", "customers": []});

    let (status, added) = admin
        .call(
            "POST",
            "/api/admin/agents",
            Some(json!({"email": "nina@northgate.test", "name": "Nina"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let nina_id: Uuid = added["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(listed_access(&admin, nina_id).await, none);
    let token = crate::auth::sign_in(
        &db,
        "nina@northgate.test",
        added["password"].as_str().unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    let nina = Client {
        cookie: format!("{}={token}", crate::auth::SESSION_COOKIE),
        ..Client::anonymous(admin.state.clone())
    };
    assert_eq!(nina.get("/api/session").await["customer_access"], none);
    assert_eq!(nina.get("/api/customers").await, json!([]));
    assert_eq!(nina.get("/api/tickets").await, json!([]));
    let (status, _) = nina
        .call("GET", &format!("/api/tickets/{brightfield_ticket}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = set_access(
        &admin,
        nina_id,
        json!({"kind": "list", "customer_ids": [brightfield]}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        nina.get("/api/customers").await,
        json!([{"id": brightfield, "name": "Brightfield", "is_help_desk": false}])
    );
    nina.get(&format!("/api/tickets/{brightfield_ticket}"))
        .await;

    crate::cli::agent(
        &db,
        crate::cli::AgentCommand::Add {
            email: "omar@northgate.test".into(),
            name: "Omar".into(),
            role: None,
            password: crate::secret::AgentPassword::given("omar's password"),
        },
    )
    .await
    .unwrap();
    let omar = crate::agents::id_by_email(&db, "omar@northgate.test")
        .await
        .unwrap();
    assert_eq!(listed_access(&admin, omar).await, none);

    let vera = crate::identities::Identity {
        issuer: "https://login.example.com/realms/staff".to_owned(),
        subject: "sub-vera".to_owned(),
        email: Some("vera.lind@example.com".to_owned()),
        email_verified: true,
        name: Some("Vera Lind".to_owned()),
        authorized_group: crate::identities::AuthorizedGroup::Member,
    };
    let signed_in = crate::identities::sign_in(&db, &vera, time::Duration::hours(12))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(listed_access(&admin, signed_in.agent).await, none);

    for agent in [admin.agent, bo] {
        assert_eq!(listed_access(&admin, agent).await, json!({"kind": "all"}));
    }
}

/// An agent made with the Administrator role has access to all customers whatever the default:
/// the first agent of an installation, and one given the role through the agent API or the
/// command line.
#[sqlx::test]
async fn a_new_administrator_has_access_to_all_customers_whatever_the_default(db: PgPool) {
    crate::agents::set_default_customer_access(
        &db,
        &Grant::command_line(),
        crate::customer_access::DefaultCustomerAccess::None,
    )
    .await
    .unwrap();
    let first = agent_named(&db, "ada@northgate.test", "Ada").await;
    let admin = Client::new(&db).await;
    assert_eq!(admin.get(DEFAULT_ACCESS).await, json!({"kind": "none"}));
    assert_eq!(listed_access(&admin, first).await, json!({"kind": "all"}));

    let administrator = role_id(&admin, true).await;
    let (status, added) = admin
        .call(
            "POST",
            "/api/admin/agents",
            Some(json!({"email": "nina@northgate.test", "name": "Nina", "role_id": administrator})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let nina: Uuid = added["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(listed_access(&admin, nina).await, json!({"kind": "all"}));

    crate::cli::agent(
        &db,
        crate::cli::AgentCommand::Add {
            email: "omar@northgate.test".into(),
            name: "Omar".into(),
            role: Some("Administrator".into()),
            password: crate::secret::AgentPassword::given("omar's password"),
        },
    )
    .await
    .unwrap();
    let omar = crate::agents::id_by_email(&db, "omar@northgate.test")
        .await
        .unwrap();
    assert_eq!(listed_access(&admin, omar).await, json!({"kind": "all"}));
}
