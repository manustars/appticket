//! What belongs to the whole installation needs access to all customers, whatever the role allows
//! (ADR 0012): add-ons and their conflicts, the state of the mail and of signing in, the record of
//! remote sessions, imports, asset kinds, topics, SLAs, the settings that go with them and the
//! inbox time limit, turning figures per agent on and off and the record of it, creating, changing
//! and retiring services, creating, offboarding and bringing back customers, registering their mail
//! domains, and sending announcements from a parent ticket and resolving its children. Managing
//! agents and roles, which need it too, are walked in `customer_access`.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// How a limited agent is refused an installation-wide operation, completing "Only an agent with
/// access to all customers can …"; `None` for an operation that is not installation-wide.
fn refusal(method: &str, path: &str) -> Option<&'static str> {
    match (method, path) {
        (_, path) if path.starts_with("/api/admin/addons") => Some("manage add-ons"),
        ("GET", "/api/admin/mail" | "/api/admin/identity-provider") => {
            Some("view the state of the mail and of signing in")
        }
        ("GET", "/api/admin/remote-sessions") => Some("read the record of remote sessions"),
        ("POST", "/api/imports" | "/api/imports/preview") => Some("import"),
        ("POST" | "PUT", path) if path.starts_with("/api/asset-kinds") => {
            Some("manage asset kinds")
        }
        ("POST" | "PUT", path) if path.starts_with("/api/topics") => Some("manage topics"),
        ("POST" | "PUT", path) if path.starts_with("/api/slas") => Some("manage SLAs"),
        ("PUT", "/api/sla-settings" | "/api/inbox-time-limit") => Some("manage SLAs"),
        ("PUT", "/api/figures-per-agent") => Some("turn figures per agent on or off"),
        ("GET", "/api/figures-per-agent/record") => Some("read the record of figures per agent"),
        // Exact paths: linking a service to a customer or an asset is not installation-wide.
        ("POST", "/api/services") => Some("add services"),
        ("PUT", "/api/services/{id}") => Some("change services"),
        ("POST", "/api/services/{id}/retire") => Some("retire services"),
        ("POST", "/api/customers/all") => Some("add customers"),
        ("POST", "/api/customers/{id}/offboard") => Some("offboard customers"),
        ("POST", "/api/customers/{id}/bring-back") => Some("bring offboarded customers back"),
        ("POST", "/api/customers/{id}/domains") => Some("register mail domains"),
        ("POST", "/api/tickets/{number}/announcements") => {
            Some("send announcements from a parent ticket")
        }
        ("POST", "/api/tickets/{number}/resolve-children") => {
            Some("resolve the children of a parent ticket")
        }
        // Adding an external reference needs access to all customers only in a system an add-on
        // lists the names of, which the body says, not the path: tested in
        // `references_within_access`. Writing an internal note needs it only on a parent ticket,
        // which the ticket says, not the path: tested in `parents_within_access`. Registering an
        // address needs it only outside the customer's mail domains: tested in
        // `requesters_within_access`.
        _ => None,
    }
}

/// What the installation-wide functions read and change, as an agent with access to all customers
/// reads it.
async fn installation(admin: &Client) -> [Value; 9] {
    [
        admin.get("/api/admin/addons").await,
        admin.get("/api/asset-kinds").await,
        admin.get("/api/topics").await,
        admin.get("/api/slas").await,
        admin.get("/api/sla-settings").await,
        admin.get("/api/inbox-time-limit").await,
        admin.get("/api/figures-per-agent/record").await,
        admin.get("/api/services").await,
        admin.get("/api/customers/all").await,
    ]
}

/// A limited agent whose role allows everything is refused on every installation-wide function,
/// on their own customer too, with a refusal that names no other customer: creating a customer
/// with Oakmont's domain and importing Oakmont do not say that Oakmont exists. Nothing changes.
/// The operations walked are those `refusal` names, pinned by the list at the end. Only a new
/// endpoint under `/api/admin/` fails here by itself, when `refusal` does not name it and it is not
/// of agents, roles or permissions; a new installation-wide operation elsewhere, such as of asset
/// kinds, topics, SLAs, services, imports or customers, is to be added to `refusal` and to the
/// list.
#[sqlx::test]
async fn a_limited_agent_is_refused_on_every_installation_wide_function(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let mail = crate::catalog::create_service(&db, "Hosted mail", "")
        .await
        .unwrap();
    crate::catalog::use_service(&db, mail, brightfield)
        .await
        .unwrap();
    let (status, body) = admin
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/domains"),
            Some(json!({"domain": "oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    crate::addons::register(&db, "watchtower", "http://192.0.2.10:8080", &[], &[])
        .await
        .unwrap();
    let laptop = testing::asset_kind(&db, "Laptop").await;
    let (status, created) = admin
        .call(
            "POST",
            "/api/topics",
            Some(json!({"names": {"en": "Mail", "it": "Posta"}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let mail_topic = created["id"].as_str().unwrap().to_owned();
    let (status, created) = admin
        .call(
            "POST",
            "/api/slas",
            Some(json!({
                "name": "Standard",
                "content": {"coverage": [], "national_holidays_closed": true},
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let standard_sla = created["id"].as_str().unwrap().to_owned();
    let brightfield_ticket = testing::ticket(&db, brightfield, None, "<a@brightfield.test>").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let before = installation(&admin).await;

    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let mut refused = Vec::new();
    for (path, operations) in spec["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            let method = method.to_uppercase();
            let Some(what) = refusal(&method, path) else {
                // Agents, roles and the product's permissions are checked in `customer_access`.
                assert!(
                    !path.starts_with("/api/admin/")
                        || [
                            "/api/admin/agents",
                            "/api/admin/roles",
                            "/api/admin/permissions"
                        ]
                        .iter()
                        .any(|checked| path.starts_with(checked)),
                    "{method} {path} is administration that does not say what it needs"
                );
                continue;
            };
            let uri = path
                .replace("{name}", "watchtower")
                .replace("{number}", &brightfield_ticket.to_string())
                .replace(
                    "{id}",
                    &if path.starts_with("/api/asset-kinds") {
                        laptop.to_string()
                    } else if path.starts_with("/api/topics") {
                        mail_topic.clone()
                    } else if path.starts_with("/api/slas") {
                        standard_sla.clone()
                    } else if path.starts_with("/api/services") {
                        mail.to_string()
                    } else {
                        brightfield.to_string()
                    },
                );
            let body = match (method.as_str(), path.as_str()) {
                ("POST", "/api/customers/all") => {
                    Some(json!({"name": "Harbor Lane", "domains": ["oakmont.test"]}))
                }
                ("POST", "/api/imports" | "/api/imports/preview") => Some(json!({"files": [
                    {"kind": "customers", "content": "name\nOakmont\nHarbor Lane\n"},
                ]})),
                ("PUT", "/api/admin/addons/{name}/enabled") => Some(json!({"enabled": false})),
                ("PUT", "/api/admin/addons/{name}/url") => {
                    Some(json!({"url": "http://198.51.100.20:8080"}))
                }
                _ => operation
                    .pointer("/requestBody/content/application~1json/schema")
                    .map(|schema| super::sample(&spec, schema)),
            };
            let (status, json) = lena.call(&method, &uri, body).await;
            assert_eq!(
                (status, &json["error"]),
                (
                    StatusCode::FORBIDDEN,
                    &json!(format!(
                        "Only an agent with access to all customers can {what}."
                    ))
                ),
                "{method} {uri}"
            );
            assert!(
                !json.to_string().contains("Oakmont"),
                "{method} {uri}: {json}"
            );
            refused.push(format!("{method} {path}"));
        }
    }
    refused.sort();
    assert_eq!(
        refused,
        [
            "GET /api/admin/addons",
            "GET /api/admin/addons/live-details-order",
            "GET /api/admin/identity-provider",
            "GET /api/admin/mail",
            "GET /api/admin/remote-sessions",
            "GET /api/figures-per-agent/record",
            "POST /api/asset-kinds",
            "POST /api/customers/all",
            "POST /api/customers/{id}/bring-back",
            "POST /api/customers/{id}/domains",
            "POST /api/customers/{id}/offboard",
            "POST /api/imports",
            "POST /api/imports/preview",
            "POST /api/services",
            "POST /api/services/{id}/retire",
            "POST /api/slas",
            "POST /api/slas/{id}/default",
            "POST /api/slas/{id}/retire",
            "POST /api/slas/{id}/versions",
            "POST /api/slas/{id}/what-if",
            "POST /api/tickets/{number}/announcements",
            "POST /api/tickets/{number}/resolve-children",
            "POST /api/topics",
            "POST /api/topics/{id}/bring-back",
            "POST /api/topics/{id}/retire",
            "PUT /api/admin/addons/live-details-order",
            "PUT /api/admin/addons/{name}/enabled",
            "PUT /api/admin/addons/{name}/url",
            "PUT /api/asset-kinds/{id}",
            "PUT /api/figures-per-agent",
            "PUT /api/inbox-time-limit",
            "PUT /api/services/{id}",
            "PUT /api/sla-settings",
            "PUT /api/slas/{id}/name",
            "PUT /api/topics/{id}/names",
            "PUT /api/topics/{id}/parent",
            "PUT /api/topics/{id}/seen-by-requesters",
        ]
    );
    assert_eq!(installation(&admin).await, before);
}

/// The same role with access to all customers gets what it got before: an agent whose role allows
/// everything, without being an Administrator, uses every installation-wide function, and a
/// refusal still names the customer a domain is registered on.
#[sqlx::test]
async fn an_agent_with_access_to_all_customers_uses_every_installation_wide_function(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let (status, body) = admin
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/domains"),
            Some(json!({"domain": "oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    crate::addons::register(&db, "watchtower", "http://192.0.2.10:8080", &[], &[])
        .await
        .unwrap();
    let everything = role_with(&db, "Everything", &Permission::ALL).await;
    let ines = Client::with_role(&db, "ines@northgate.test", everything).await;

    let addons = ines.get("/api/admin/addons").await;
    assert_eq!(addons[0]["name"], "watchtower", "{addons}");
    for (uri, body) in [
        (
            "/api/admin/addons/watchtower/url",
            json!({"url": "http://198.51.100.20:8080"}),
        ),
        (
            "/api/admin/addons/watchtower/enabled",
            json!({"enabled": false}),
        ),
    ] {
        let (status, json) = ines.call("PUT", uri, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "PUT {uri}: {json}");
    }
    ines.get("/api/admin/mail").await;
    ines.get("/api/admin/identity-provider").await;
    ines.get("/api/admin/remote-sessions").await;

    let import = json!({"files": [{"kind": "customers", "content": "name\nHarbor Lane\n"}]});
    for uri in ["/api/imports/preview", "/api/imports"] {
        let (status, json) = ines.call("POST", uri, Some(import.clone())).await;
        assert_eq!(status, StatusCode::OK, "POST {uri}: {json}");
    }

    let (status, created) = ines
        .call(
            "POST",
            "/api/asset-kinds",
            Some(json!({"name": "Laptop", "moves_with_holder": true})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, json) = ines
        .call(
            "PUT",
            &format!("/api/asset-kinds/{}", created["id"].as_str().unwrap()),
            Some(json!({"name": "Notebook", "moves_with_holder": true})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let (status, created) = ines
        .call(
            "POST",
            "/api/topics",
            Some(json!({"names": {"en": "Mail", "it": "Posta"}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, json) = ines
        .call(
            "PUT",
            &format!("/api/topics/{}/names", created["id"].as_str().unwrap()),
            Some(json!({"names": {"en": "E-mail", "it": "Posta elettronica"}})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let (status, created) = ines
        .call(
            "POST",
            "/api/slas",
            Some(json!({
                "name": "Standard",
                "content": {"coverage": [], "national_holidays_closed": true},
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let (status, json) = ines
        .call(
            "PUT",
            &format!("/api/slas/{}/name", created["id"].as_str().unwrap()),
            Some(json!({"name": "Office hours"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = ines
        .call(
            "PUT",
            "/api/sla-settings",
            Some(json!({
                "country": "IT",
                "time_zone": "Europe/Rome",
                "deadlines_to_respect_percent": 95,
                "at_risk_below_percent": 20,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let limit = json!({"limit": null});
    ines.does(
        "PUT",
        "/api/inbox-time-limit",
        limit,
        StatusCode::NO_CONTENT,
    )
    .await;

    for figures in [
        json!({"on": true, "acknowledged": true}),
        json!({"on": false}),
    ] {
        ines.does(
            "PUT",
            "/api/figures-per-agent",
            figures,
            StatusCode::NO_CONTENT,
        )
        .await;
    }
    let record = ines.get("/api/figures-per-agent/record").await;
    assert_eq!(record.as_array().unwrap().len(), 2, "{record}");

    let (status, created) = ines
        .call(
            "POST",
            "/api/services",
            Some(json!({"name": "Hosted mail"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let service = format!("/api/services/{}", created["id"].as_str().unwrap());
    let (status, json) = ines
        .call(
            "PUT",
            &service,
            Some(json!({"name": "Mail", "description": "Mailboxes"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = ines.call("POST", &format!("{service}/retire"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let services = ines.get("/api/services").await;
    assert_eq!(services[0]["name"], "Mail", "{services}");
    assert!(services[0]["retired_at"].is_string(), "{services}");

    let (status, json) = ines
        .call(
            "POST",
            "/api/customers/all",
            Some(json!({"name": "Fernwood", "domains": ["oakmont.test"]})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert!(
        json["error"].as_str().unwrap().contains("Oakmont"),
        "{json}"
    );
    let (status, json) = ines
        .call(
            "POST",
            "/api/customers/all",
            Some(json!({"name": "Fernwood", "domains": ["fernwood.test"]})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    for action in ["offboard", "bring-back"] {
        let uri = format!("/api/customers/{brightfield}/{action}");
        let (status, json) = ines.call("POST", &uri, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "POST {uri}: {json}");
    }

    let customers = ines.get("/api/customers/all").await;
    let names: Vec<&str> = customers
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Brightfield", "Fernwood", "Harbor Lane", "Oakmont"]);
}

/// Offboarding a customer, and bringing one back, is refused to a limited agent before anything is
/// looked up: their own customer, a customer outside their access and one that does not exist get
/// the same answer, so that it says nothing of which customers exist.
#[sqlx::test]
async fn offboarding_answers_a_limited_agent_alike_for_every_customer(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCustomers],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    // Every customer refused alike, by the same words.
    let refused_alike = |action: &'static str, what: &'static str| {
        let lena = &lena;
        async move {
            let mut answers = Vec::new();
            for customer in [brightfield, oakmont, Uuid::new_v4()] {
                let uri = format!("/api/customers/{customer}/{action}");
                answers.push(lena.call("POST", &uri, None).await);
            }
            let refused = (
                StatusCode::FORBIDDEN,
                json!({"error": format!("Only an agent with access to all customers can {what}.")}),
            );
            assert_eq!(
                answers,
                [refused.clone(), refused.clone(), refused],
                "{action}"
            );
        }
    };

    refused_alike("offboard", "offboard customers").await;
    assert!(
        admin
            .get("/api/customers/all")
            .await
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["offboarded_at"].is_null())
    );
    for customer in [brightfield, oakmont] {
        let (status, json) = admin
            .call("POST", &format!("/api/customers/{customer}/offboard"), None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    refused_alike("bring-back", "bring offboarded customers back").await;
    let customers = admin.get("/api/customers/all").await;
    assert!(
        customers
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["offboarded_at"].is_string()),
        "{customers}"
    );
}

/// The list of asset kinds is not administration: a limited agent who manages the catalog reads it
/// to add an asset of their customer.
#[sqlx::test]
async fn a_limited_agent_reads_the_asset_kinds_to_add_an_asset(db: PgPool) {
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::customer(&db, "Oakmont").await;
    testing::asset_kind(&db, "Laptop").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let kinds = lena.get("/api/asset-kinds").await;
    assert_eq!(kinds[0]["name"], "Laptop", "{kinds}");
    let (status, json) = lena
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/assets"),
            Some(json!({"kind_id": kinds[0]["id"], "name": "LT-0042"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
}
