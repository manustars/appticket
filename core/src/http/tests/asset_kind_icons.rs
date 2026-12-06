//! The icon of each asset kind: chosen from a fixed set by those who manage the catalog, generic
//! until then, and carried by the reads of assets beside the kind's name.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// The icons a kind can have, as the issue lists them.
const ICONS: [&str; 12] = [
    "workstation",
    "laptop",
    "server",
    "firewall",
    "switch",
    "access_point",
    "nas",
    "printer",
    "phone",
    "application",
    "licence",
    "generic",
];

/// The kinds as the API lists them, as `(name, icon)`.
async fn icons(api: &Client) -> Vec<(String, String)> {
    let kinds = api.get("/api/asset-kinds").await;
    kinds
        .as_array()
        .unwrap()
        .iter()
        .map(|k| {
            (
                k["name"].as_str().unwrap().to_owned(),
                k["icon"].as_str().unwrap_or("none").to_owned(),
            )
        })
        .collect()
}

/// The kinds a help desk had before icons get the generic one.
#[sqlx::test(migrations = false)]
async fn the_upgrade_gives_every_existing_kind_the_generic_icon(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "asset kind icons")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    // Written directly, as the core of before stored a kind.
    for (name, moves) in [("Laptop", true), ("Printer", false)] {
        sqlx::query("INSERT INTO asset_kinds (id, name, moves_with_holder) VALUES ($1, $2, $3)")
            .bind(Uuid::new_v4())
            .bind(name)
            .bind(moves)
            .execute(&db)
            .await
            .unwrap();
    }

    migrator.run(&db).await.unwrap();
    let api = Client::new(&db).await;
    assert_eq!(
        icons(&api).await,
        [
            ("Laptop".to_owned(), "generic".to_owned()),
            ("Printer".to_owned(), "generic".to_owned()),
        ]
    );
}

/// The upgrade that adds the access point icon leaves every kind with the icon it had, and a kind
/// can be given the new icon afterwards.
#[sqlx::test(migrations = false)]
async fn the_upgrade_to_the_access_point_icon_keeps_every_kind_s_icon(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "access point icon")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let wireless = Uuid::new_v4();
    // Written directly, as the core of before stored a kind.
    for (id, name, icon) in [
        (Uuid::new_v4(), "Firewall", "firewall"),
        (Uuid::new_v4(), "Laptop", "laptop"),
        (wireless, "Wireless", "switch"),
    ] {
        sqlx::query(
            "INSERT INTO asset_kinds (id, name, moves_with_holder, icon) \
             VALUES ($1, $2, false, $3)",
        )
        .bind(id)
        .bind(name)
        .bind(icon)
        .execute(&db)
        .await
        .unwrap();
    }

    migrator.run(&db).await.unwrap();
    let api = Client::new(&db).await;
    let pair = |name: &str, icon: &str| (name.to_owned(), icon.to_owned());
    assert_eq!(
        icons(&api).await,
        [
            pair("Firewall", "firewall"),
            pair("Laptop", "laptop"),
            pair("Wireless", "switch"),
        ]
    );
    let body = json!({"name": "Wireless", "moves_with_holder": false, "icon": "access_point"});
    let (status, json) = api
        .call("PUT", &format!("/api/asset-kinds/{wireless}"), Some(body))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(icon_of(&api, &wireless.to_string()).await, "access_point");
}

/// A kind added with the access point icon keeps it, and its assets carry it.
#[sqlx::test]
async fn a_kind_can_have_the_access_point_icon(db: PgPool) {
    let api = Client::new(&db).await;
    let wireless = add_kind(
        &api,
        json!({"name": "Wireless", "moves_with_holder": false, "icon": "access_point"}),
    )
    .await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ap = testing::asset(&db, brightfield, "Wireless", "AP-BF-01").await;

    assert_eq!(
        api.get("/api/asset-kinds").await,
        json!([{
            "id": wireless, "name": "Wireless", "moves_with_holder": false,
            "icon": "access_point"
        }])
    );
    assert_eq!(
        api.get(&format!("/api/assets/{ap}")).await["kind_icon"],
        "access_point"
    );
}

/// The icon of the kind `id`, as the API lists it.
async fn icon_of(api: &Client, id: &str) -> Value {
    let kinds = api.get("/api/asset-kinds").await;
    kinds
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == id)
        .map(|k| k["icon"].clone())
        .unwrap_or(Value::Null)
}

/// Adds a kind through the API with `body`, and answers its id.
async fn add_kind(api: &Client, body: Value) -> String {
    let (status, created) = api.call("POST", "/api/asset-kinds", Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created["id"].as_str().unwrap().to_owned()
}

/// Those who manage the catalog choose a kind's icon when they add it or later; a kind added
/// without one is generic, and a kind changed without one keeps its own.
#[sqlx::test]
async fn those_who_manage_the_catalog_choose_any_icon_of_the_set(db: PgPool) {
    let api = Client::new(&db).await;
    let server = add_kind(
        &api,
        json!({"name": "Server", "moves_with_holder": false, "icon": "server"}),
    )
    .await;
    let laptop = add_kind(&api, json!({"name": "Laptop", "moves_with_holder": true})).await;
    assert_eq!(icon_of(&api, &server).await, "server");
    assert_eq!(icon_of(&api, &laptop).await, "generic");

    let path = format!("/api/asset-kinds/{laptop}");
    for icon in ICONS {
        let body = json!({"name": "Laptop", "moves_with_holder": true, "icon": icon});
        let (status, json) = api.call("PUT", &path, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{icon}: {json}");
        assert_eq!(icon_of(&api, &laptop).await, icon);
    }

    let body = json!({"name": "Laptop", "moves_with_holder": true, "icon": "laptop"});
    let (status, json) = api.call("PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let renamed = json!({"name": "Notebook", "moves_with_holder": false});
    let (status, json) = api.call("PUT", &path, Some(renamed)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        api.get("/api/asset-kinds").await[0],
        json!({"id": laptop, "name": "Notebook", "moves_with_holder": false, "icon": "laptop"}),
        "changed, with the icon it had"
    );
}

/// Choosing an icon needs managing the catalog, and access to all customers as every change to
/// the kinds does; every agent reads the icons.
#[sqlx::test]
async fn choosing_an_icon_needs_managing_the_catalog(db: PgPool) {
    let api = Client::new(&db).await;
    let printer = add_kind(
        &api,
        json!({"name": "Printer", "moves_with_holder": false, "icon": "printer"}),
    )
    .await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let worker = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;
    let limited_manager = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let path = format!("/api/asset-kinds/{printer}");
    let change = json!({"name": "Printer", "moves_with_holder": false, "icon": "phone"});
    let add = json!({"name": "Phone", "moves_with_holder": false, "icon": "phone"});
    for (who, refusal) in [
        (
            &worker,
            "Your role does not allow managing assets and services.",
        ),
        (
            &limited_manager,
            "Only an agent with access to all customers can manage asset kinds.",
        ),
    ] {
        let (status, json) = who.call("PUT", &path, Some(change.clone())).await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::FORBIDDEN, Some(refusal))
        );
        let (status, json) = who
            .call("POST", "/api/asset-kinds", Some(add.clone()))
            .await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::FORBIDDEN, Some(refusal))
        );
        // Refused for the permission before the icon is looked at.
        let unknown = json!({"name": "Printer", "moves_with_holder": false, "icon": "rocket"});
        let (status, _) = who.call("PUT", &path, Some(unknown)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(icon_of(who, &printer).await, "printer", "read, unchanged");
    }
    assert_eq!(
        api.get("/api/asset-kinds").await.as_array().unwrap().len(),
        1
    );
}

/// An icon outside the set is refused, with the icons there are, and changes nothing.
#[sqlx::test]
async fn an_unknown_icon_is_refused(db: PgPool) {
    let api = Client::new(&db).await;
    let printer = add_kind(
        &api,
        json!({"name": "Printer", "moves_with_holder": false, "icon": "printer"}),
    )
    .await;
    let refusal = |icon: &str| {
        format!(
            "There is no icon called {icon:?}: an asset kind's icon is one of workstation, \
             laptop, server, firewall, switch, access_point, nas, printer, phone, application, \
             licence, generic."
        )
    };

    for icon in [
        "rocket",
        "Server",
        " server ",
        "",
        "license",
        "access point",
        "access-point",
        "accesspoint",
        "Access_Point",
    ] {
        let body = json!({"name": "Printer", "moves_with_holder": true, "icon": icon});
        let path = format!("/api/asset-kinds/{printer}");
        let (status, json) = api.call("PUT", &path, Some(body)).await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some(refusal(icon).as_str()))
        );
        let body = json!({"name": "Rocket", "moves_with_holder": false, "icon": icon});
        let (status, json) = api.call("POST", "/api/asset-kinds", Some(body)).await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::BAD_REQUEST, Some(refusal(icon).as_str()))
        );
    }
    assert_eq!(
        api.get("/api/asset-kinds").await,
        json!([{"id": printer, "name": "Printer", "moves_with_holder": false, "icon": "printer"}]),
        "nothing changed, nothing added"
    );
}

/// Add-ons map their kinds by name and never set an icon: the kinds' routes are not theirs, and
/// an icon sent with an asset they supply changes no kind.
#[sqlx::test]
async fn add_ons_cannot_set_icons(db: PgPool) {
    let api = Client::new(&db).await;
    let server = add_kind(
        &api,
        json!({"name": "Server", "moves_with_holder": false, "icon": "server"}),
    )
    .await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let registered = testing::addon(&db, "watchtower").await;
    let addon = Client::new_with_token(&db, &registered.token, api.agent);

    let (status, _) = addon
        .call(
            "PUT",
            &format!("/api/asset-kinds/{server}"),
            Some(json!({"name": "Server", "moves_with_holder": false, "icon": "nas"})),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = addon
        .call(
            "POST",
            "/api/asset-kinds",
            Some(json!({"name": "Appliance", "moves_with_holder": false, "icon": "nas"})),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, supplied) = addon
        .call(
            "POST",
            "/api/addon/assets",
            Some(json!({
                "reference": "host-1042", "customer_id": brightfield, "kind": "server",
                "name": "SRV-01", "icon": "nas", "kind_icon": "nas"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{supplied}");
    let id = supplied["id"].as_str().unwrap();
    let (status, json) = addon
        .call(
            "PUT",
            &format!("/api/addon/assets/{id}"),
            Some(json!({"kind": "Server", "name": "SRV-01", "kind_icon": "firewall"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");

    assert_eq!(
        api.get("/api/asset-kinds").await,
        json!([{"id": server, "name": "Server", "moves_with_holder": false, "icon": "server"}]),
        "the kind keeps the icon agents chose, and no kind was added"
    );
    assert_eq!(
        api.get(&format!("/api/assets/{id}")).await["kind_icon"],
        "server"
    );
}

/// The reads of assets carry the icon of each asset's kind, as it is now, for the assets within
/// the agent's customer access only.
#[sqlx::test]
async fn the_reads_of_assets_carry_their_kind_s_icon(db: PgPool) {
    let api = Client::new(&db).await;
    let laptop = add_kind(
        &api,
        json!({"name": "Laptop", "moves_with_holder": true, "icon": "laptop"}),
    )
    .await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let pc = testing::asset(&db, brightfield, "Laptop", "PC-BF-01").await;
    let other_pc = testing::asset(&db, oakmont, "Laptop", "PC-OM-01").await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    // What each read says of the assets it gives, as (name, kind icon).
    let read = |answer: &Value| -> Vec<(String, String)> {
        let list = match answer.as_array() {
            Some(list) => list.clone(),
            None => vec![answer.clone()],
        };
        list.iter()
            .map(|a| {
                (
                    a["name"].as_str().unwrap().to_owned(),
                    a["kind_icon"].as_str().unwrap_or("none").to_owned(),
                )
            })
            .collect()
    };
    let pair = |name: &str, icon: &str| (name.to_owned(), icon.to_owned());
    let reads = [
        "/api/assets".to_owned(),
        format!("/api/assets/{pc}"),
        format!("/api/customers/{brightfield}/assets"),
    ];

    for path in &reads {
        assert_eq!(
            read(&limited.get(path).await),
            [pair("PC-BF-01", "laptop")],
            "{path}"
        );
    }
    assert_eq!(
        read(&api.get("/api/assets").await),
        [pair("PC-BF-01", "laptop"), pair("PC-OM-01", "laptop")]
    );
    for path in [
        format!("/api/assets/{other_pc}"),
        format!("/api/customers/{oakmont}/assets"),
    ] {
        let (status, _) = limited.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }

    let path = format!("/api/asset-kinds/{laptop}");
    let body = json!({"name": "Laptop", "moves_with_holder": true, "icon": "workstation"});
    let (status, json) = api.call("PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    for path in &reads {
        assert_eq!(
            read(&limited.get(path).await),
            [pair("PC-BF-01", "workstation")],
            "{path}"
        );
    }
}
