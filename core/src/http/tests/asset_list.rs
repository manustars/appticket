//! The assets of every customer within the agent's customer access in one list, with a search and
//! filters, and one asset by its id (ADR 0012, ADR 0015): for an agent limited to Brightfield,
//! Oakmont's assets are in neither, whatever the search or the filters say.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::addons::CATALOG_WRITE;
use crate::customer_access::CustomerAccess;
use crate::requesters::RequesterDetails;
use crate::testing;

/// The hardware UUID watchtower supplies Brightfield's server with, as the core keeps it.
const SERVER_UUID: &str = "7d3a9c1e-5b2f-4e8a-9c61-0f2b8d4e6a13";
/// The hardware UUID watchtower supplies Oakmont's laptop with.
const OAKMONT_LAPTOP_UUID: &str = "2b6f0d48-91c3-4a7e-b5d2-6e8f1a3c9b07";

/// Brightfield's and Oakmont's catalogs, set up by an Administrator and the add-ons watchtower,
/// which supplies a server to Brightfield and a laptop to Oakmont, and lantern, linked to a
/// computer of each:
///
/// | Customer    | Asset     | Kind    | Serial number | Site, where it is      | Holder      |
/// |-------------|-----------|---------|---------------|------------------------|-------------|
/// | Brightfield | LT-BF-01  | Laptop  | SN-BF-0001    | Warehouse, Head office | Ada Brennan |
/// | Brightfield | PC-BF-02  | Desktop |               | Head office            |             |
/// | Brightfield | PR-BF-01  | Printer | SN-BF-0002    | Warehouse              |             |
/// | Brightfield | SRV-BF-01 | Server  |               | Head office            |             |
/// | Brightfield | TAG_BF_04 | Desktop |               |                        |             |
/// | Brightfield | UPS 100%  | Printer |               |                        |             |
/// | Brightfield | PC-BF-09  | Desktop | (retired)     |                        |             |
/// | Oakmont     | LT-OM-01  | Laptop  | SN-OM-0001    | none, Depot            | Mia Brennan |
/// | Oakmont     | PC-OM-02  | Desktop |               | Depot                  |             |
struct Catalogs {
    admin: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    head_office: Uuid,
    warehouse: Uuid,
    depot: Uuid,
    laptop_kind: Uuid,
    printer_kind: Uuid,
    /// Brightfield's laptop, which Ada holds.
    laptop: Uuid,
    /// Brightfield's retired computer.
    retired: Uuid,
    /// Oakmont's computer, which lantern is linked to.
    oakmont_computer: Uuid,
}

impl Catalogs {
    /// The names of the assets `agent` finds with the query `query`, in the list's order.
    async fn names(&self, agent: &Client, query: &str) -> Vec<String> {
        names(&agent.get(&format!("/api/assets{query}")).await)
    }
}

/// The names of a list of assets, in its order.
fn names(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|asset| asset["name"].as_str().unwrap().to_owned())
        .collect()
}

/// A requester of `customer` called `name`, at `site`.
async fn requester(db: &PgPool, customer: Uuid, email: &str, name: &str, site: Uuid) -> Uuid {
    let requester = testing::requester(db, customer, email).await;
    let details = RequesterDetails {
        name: Some(name.to_owned()),
        site_id: Some(site),
        ..Default::default()
    };
    crate::requesters::update(db, requester, &details)
        .await
        .unwrap();
    requester
}

/// Asks `agent` for `uri` and expects a success, answering its body.
async fn succeeds(agent: &Client, method: &str, uri: &str, body: Value) -> Value {
    let (status, json) = agent.call(method, uri, Some(body)).await;
    assert!(status.is_success(), "{method} {uri}: {status} {json}");
    json
}

async fn catalogs(db: &PgPool) -> Catalogs {
    let admin = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let site = |customer: Uuid, name: &'static str| async move {
        crate::sites::create(db, customer, name, "Via dei Tigli 1")
            .await
            .unwrap()
    };
    let head_office = site(brightfield, "Head office").await;
    let warehouse = site(brightfield, "Warehouse").await;
    let depot = site(oakmont, "Depot").await;
    let ada = requester(
        db,
        brightfield,
        "ada@brightfield.test",
        "Ada Brennan",
        head_office,
    )
    .await;
    let mia = requester(db, oakmont, "mia@oakmont.test", "Mia Brennan", depot).await;

    let kind = |name: &'static str, moves_with_holder: bool| {
        let admin = &admin;
        async move {
            let created = succeeds(
                admin,
                "POST",
                "/api/asset-kinds",
                json!({"name": name, "moves_with_holder": moves_with_holder}),
            )
            .await;
            Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()
        }
    };
    let laptop_kind = kind("Laptop", true).await;
    let printer_kind = kind("Printer", false).await;
    let desktop_kind = kind("Desktop", false).await;
    kind("Server", false).await;

    let asset = |customer: Uuid, fields: Value| {
        let admin = &admin;
        async move {
            let created = succeeds(
                admin,
                "POST",
                &format!("/api/customers/{customer}/assets"),
                fields,
            )
            .await;
            Uuid::parse_str(created["id"].as_str().unwrap()).unwrap()
        }
    };
    let laptop = asset(
        brightfield,
        json!({"kind_id": laptop_kind, "name": "LT-BF-01", "serial_number": "SN-BF-0001",
               "site_id": warehouse, "holder_id": ada}),
    )
    .await;
    asset(
        brightfield,
        json!({"kind_id": printer_kind, "name": "PR-BF-01", "serial_number": "SN-BF-0002",
               "site_id": warehouse}),
    )
    .await;
    let brightfield_computer = asset(
        brightfield,
        json!({"kind_id": desktop_kind, "name": "PC-BF-02", "site_id": head_office}),
    )
    .await;
    asset(
        brightfield,
        json!({"kind_id": desktop_kind, "name": "TAG_BF_04"}),
    )
    .await;
    asset(
        brightfield,
        json!({"kind_id": printer_kind, "name": "UPS 100%"}),
    )
    .await;
    let retired = asset(
        brightfield,
        json!({"kind_id": desktop_kind, "name": "PC-BF-09"}),
    )
    .await;
    succeeds(
        &admin,
        "POST",
        &format!("/api/assets/{retired}/retire"),
        Value::Null,
    )
    .await;
    let oakmont_computer = asset(
        oakmont,
        json!({"kind_id": desktop_kind, "name": "PC-OM-02", "site_id": depot}),
    )
    .await;

    let watchtower = addon(db, &admin, "watchtower", &[CATALOG_WRITE]).await;
    succeeds(
        &watchtower,
        "POST",
        "/api/addon/assets",
        json!({"reference": "host-bf", "customer_id": brightfield, "kind": "Server",
               "name": "SRV-BF-01", "hardware_uuid": "{7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13}",
               "site": "Head office"}),
    )
    .await;
    let oakmont_laptop = succeeds(
        &watchtower,
        "POST",
        "/api/addon/assets",
        json!({"reference": "host-om", "customer_id": oakmont, "kind": "Laptop",
               "name": "LT-OM-01", "serial_number": "SN-OM-0001",
               "hardware_uuid": OAKMONT_LAPTOP_UUID}),
    )
    .await;
    succeeds(
        &admin,
        "PUT",
        &format!("/api/assets/{}", oakmont_laptop["id"].as_str().unwrap()),
        json!({"kind_id": laptop_kind, "name": "LT-OM-01", "serial_number": "SN-OM-0001",
               "holder_id": mia}),
    )
    .await;
    addon(db, &admin, "lantern", &[CATALOG_WRITE]).await;
    testing::link_addon(db, brightfield_computer, "lantern", "lantern-bf").await;
    testing::link_addon(db, oakmont_computer, "lantern", "lantern-om").await;

    Catalogs {
        admin,
        brightfield,
        oakmont,
        head_office,
        warehouse,
        depot,
        laptop_kind,
        printer_kind,
        laptop,
        retired,
        oakmont_computer,
    }
}

/// An agent limited to Brightfield lists Brightfield's assets only; one with access to all
/// customers lists every customer's, and one with access to none lists none. Each asset comes with
/// its kind, customer, site, holder, source and linked add-ons, by name.
#[sqlx::test]
async fn the_asset_list_holds_the_assets_of_the_customers_within_the_access(db: PgPool) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let nobody = agent_with(
        &db,
        "nina@northgate.test",
        &[],
        &CustomerAccess::Only(vec![]),
    )
    .await;

    let brightfield = [
        "LT-BF-01",
        "PC-BF-02",
        "PR-BF-01",
        "SRV-BF-01",
        "TAG_BF_04",
        "UPS 100%",
    ];
    assert_eq!(c.names(&limited, "").await, brightfield);
    assert_eq!(
        c.names(&all_customers, "").await,
        [
            "LT-BF-01",
            "LT-OM-01",
            "PC-BF-02",
            "PC-OM-02",
            "PR-BF-01",
            "SRV-BF-01",
            "TAG_BF_04",
            "UPS 100%",
        ]
    );
    assert!(c.names(&nobody, "").await.is_empty());

    let listed = limited.get("/api/assets").await;
    let laptop = &listed[0];
    assert_eq!(laptop["id"], json!(c.laptop), "{laptop}");
    assert_eq!(
        (
            &laptop["kind"],
            &laptop["moves_with_holder"],
            &laptop["customer_id"],
            &laptop["customer_name"],
            &laptop["serial_number"],
            &laptop["site"]["id"],
            &laptop["at_site"]["id"],
            &laptop["holder"]["name"],
        ),
        (
            &json!("Laptop"),
            &json!(true),
            &json!(c.brightfield),
            &json!("Brightfield"),
            &json!("SN-BF-0001"),
            &json!(c.warehouse),
            &json!(c.head_office),
            &json!("Ada Brennan"),
        ),
        "{laptop}"
    );
    let server = &listed[3];
    assert_eq!(
        (
            &server["source_addon"],
            &server["reference"],
            &server["hardware_uuid"]
        ),
        (&json!("watchtower"), &json!("host-bf"), &json!(SERVER_UUID)),
        "{server}"
    );
    assert_eq!(
        listed[1]["linked_addons"],
        json!([{"addon": "lantern", "addon_display_name": null, "reference": "lantern-bf"}]),
        "{listed}"
    );
}

/// Retired assets are left out unless the list is asked to include them, and then come with
/// the others, by name.
#[sqlx::test]
async fn retired_assets_are_listed_only_when_asked_for(db: PgPool) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    for agent in [&limited, &c.admin] {
        assert!(!c.names(agent, "").await.contains(&"PC-BF-09".to_owned()));
        assert!(
            !c.names(agent, "?include_retired=false")
                .await
                .contains(&"PC-BF-09".to_owned())
        );
    }
    assert_eq!(
        c.names(&limited, "?include_retired=true").await,
        [
            "LT-BF-01",
            "PC-BF-02",
            "PC-BF-09",
            "PR-BF-01",
            "SRV-BF-01",
            "TAG_BF_04",
            "UPS 100%",
        ]
    );
    let listed = limited.get("/api/assets?include_retired=true").await;
    let retired = &listed[2];
    assert_eq!(retired["id"], json!(c.retired), "{retired}");
    assert!(retired["retired_at"].is_string(), "{retired}");
}

/// One asset is read by its id, retired ones included, with what the list says of it. An asset of
/// a customer outside the access is not found, with the very answer given for an id no asset has.
#[sqlx::test]
async fn one_asset_is_read_by_its_id_and_is_not_found_outside_the_access(db: PgPool) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;

    let listed = limited.get("/api/assets?include_retired=true").await;
    for asset in listed.as_array().unwrap() {
        let id = asset["id"].as_str().unwrap();
        assert_eq!(&limited.get(&format!("/api/assets/{id}")).await, asset);
    }
    let retired = limited.get(&format!("/api/assets/{}", c.retired)).await;
    assert_eq!(retired["name"], "PC-BF-09", "{retired}");

    let outside = limited
        .call("GET", &format!("/api/assets/{}", c.oakmont_computer), None)
        .await;
    assert_eq!(outside.0, StatusCode::NOT_FOUND);
    let unknown = format!("/api/assets/{}", Uuid::new_v4());
    assert_eq!(outside, limited.call("GET", &unknown, None).await);
    assert_eq!(outside, all_customers.call("GET", &unknown, None).await);
    let oakmont = all_customers
        .get(&format!("/api/assets/{}", c.oakmont_computer))
        .await;
    assert_eq!(oakmont["customer_name"], "Oakmont", "{oakmont}");
}

/// The search finds a name, a serial number, a hardware UUID or a holder's name, ignoring case,
/// among the assets within the access only: a hardware UUID as an agent may type it, whole or in
/// part, with or without its hyphens and braces, in any case, from 8 of its digits on, so that a
/// short word such as a holder's name does not find it by chance.
#[sqlx::test]
async fn the_search_finds_names_serial_numbers_hardware_uuids_and_holders_within_the_access(
    db: PgPool,
) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;

    for (query, of_brightfield, of_oakmont) in [
        ("lt-", &["LT-BF-01"][..], &["LT-OM-01"][..]),
        ("sn-bf-000", &["LT-BF-01", "PR-BF-01"], &[]),
        ("SN-om", &[], &["LT-OM-01"]),
        ("BRENNAN", &["LT-BF-01"], &["LT-OM-01"]),
        ("ada", &["LT-BF-01"], &[]),
        ("mia%20b", &[], &["LT-OM-01"]),
        ("OM", &[], &["LT-OM-01", "PC-OM-02"]),
        (SERVER_UUID, &["SRV-BF-01"], &[]),
        (
            "%7B7D3A9C1E-5B2F-4E8A-9C61-0F2B8D4E6A13%7D",
            &["SRV-BF-01"],
            &[],
        ),
        ("7D3A9C1E5B2F4E8A9C610F2B8D4E6A13", &["SRV-BF-01"], &[]),
        ("5b2f-4E8A", &["SRV-BF-01"], &[]),
        ("0f2b8d4e6a13", &["SRV-BF-01"], &[]),
        (OAKMONT_LAPTOP_UUID, &[], &["LT-OM-01"]),
        ("2B6F0D48", &[], &["LT-OM-01"]),
        // Fewer than 8 digits of a hardware UUID, or none at all, find none.
        ("5b2f4e8", &[], &[]),
        ("%7B%7D", &[], &[]),
    ] {
        let uri = format!("?q={query}");
        assert_eq!(c.names(&limited, &uri).await, of_brightfield, "{query}");
        let mut everyone = [of_brightfield, of_oakmont].concat();
        everyone.sort_unstable();
        assert_eq!(c.names(&all_customers, &uri).await, everyone, "{query}");
    }
    assert_eq!(
        c.names(&limited, "?q=%20%20").await,
        c.names(&limited, "").await,
        "a blank search is none"
    );
}

/// `%` and `_` in the search are the characters themselves, not patterns.
#[sqlx::test]
async fn percent_and_underscore_in_the_search_are_found_as_they_are(db: PgPool) {
    let c = catalogs(&db).await;
    for (query, found) in [
        ("%25", "UPS 100%"),
        ("100%25", "UPS 100%"),
        ("_", "TAG_BF_04"),
        ("G_B", "TAG_BF_04"),
    ] {
        assert_eq!(
            c.names(&c.admin, &format!("?q={query}")).await,
            [found],
            "{query}"
        );
    }
}

/// The list is filtered by customer, by the site an asset is at (its holder's, for a kind that
/// moves with its holder), by kind and by add-on, as the asset's source or linked to it; the
/// filters combine with each other, with the search and with retired assets.
#[sqlx::test]
async fn the_filters_combine(db: PgPool) {
    let c = catalogs(&db).await;
    let (brightfield, oakmont) = (c.brightfield, c.oakmont);
    let (head_office, warehouse) = (c.head_office, c.warehouse);
    let (laptop, printer) = (c.laptop_kind, c.printer_kind);
    for (query, found) in [
        (
            format!("customer={brightfield}"),
            &[
                "LT-BF-01",
                "PC-BF-02",
                "PR-BF-01",
                "SRV-BF-01",
                "TAG_BF_04",
                "UPS 100%",
            ][..],
        ),
        (format!("customer={oakmont}"), &["LT-OM-01", "PC-OM-02"]),
        (
            format!("site={head_office}"),
            &["LT-BF-01", "PC-BF-02", "SRV-BF-01"],
        ),
        (format!("site={warehouse}"), &["PR-BF-01"]),
        (format!("kind={laptop}"), &["LT-BF-01", "LT-OM-01"]),
        (format!("kind={printer}"), &["PR-BF-01", "UPS 100%"]),
        ("addon=watchtower".to_owned(), &["LT-OM-01", "SRV-BF-01"]),
        ("addon=lantern".to_owned(), &["PC-BF-02", "PC-OM-02"]),
        ("addon=beacon".to_owned(), &[]),
        (format!("customer={oakmont}&kind={laptop}"), &["LT-OM-01"]),
        (format!("customer={oakmont}&site={head_office}"), &[]),
        (format!("site={head_office}&addon=lantern"), &["PC-BF-02"]),
        (format!("kind={printer}&q=ups"), &["UPS 100%"]),
        (
            format!("customer={brightfield}&q=pc&include_retired=true"),
            &["PC-BF-02", "PC-BF-09"],
        ),
    ] {
        assert_eq!(
            c.names(&c.admin, &format!("?{query}")).await,
            found,
            "{query}"
        );
    }
}

/// A filter naming a customer or a site outside the access finds nothing, as one naming a
/// customer or a site that does not exist; the kind and add-on filters find only the assets within
/// the access.
#[sqlx::test]
async fn filters_find_nothing_outside_the_access(db: PgPool) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    for (outside, unknown) in [
        (
            format!("customer={}", c.oakmont),
            format!("customer={}", Uuid::new_v4()),
        ),
        (
            format!("site={}", c.depot),
            format!("site={}", Uuid::new_v4()),
        ),
    ] {
        let answer = limited
            .call("GET", &format!("/api/assets?{outside}"), None)
            .await;
        assert_eq!(answer, (StatusCode::OK, json!([])), "{outside}");
        assert_eq!(
            answer,
            limited
                .call("GET", &format!("/api/assets?{unknown}"), None)
                .await
        );
    }
    assert_eq!(
        c.names(&limited, &format!("?kind={}", c.laptop_kind)).await,
        ["LT-BF-01"]
    );
    assert_eq!(c.names(&limited, "?addon=watchtower").await, ["SRV-BF-01"]);
    assert_eq!(c.names(&limited, "?addon=lantern").await, ["PC-BF-02"]);
}

/// Opens a ticket of `customer` on `assets` as `agent`, answering its number.
async fn open_ticket(agent: &Client, customer: Uuid, assets: &[Uuid]) -> i64 {
    let opened = succeeds(
        agent,
        "POST",
        "/api/tickets",
        json!({"customer_id": customer, "title": "Cannot print", "asset_ids": assets}),
    )
    .await;
    opened["number"].as_i64().unwrap()
}

/// The ticket filter lists the assets a ticket links, as a ticket shows them beside its
/// conversation: a retired one only when retired assets are asked for, as in the rest of the list,
/// and combined with the other filters. A ticket of a customer outside the access finds none, as a
/// number no ticket has and a ticket linking no asset do, as other filters naming what is outside
/// the access find nothing.
#[sqlx::test]
async fn the_ticket_filter_lists_the_assets_a_ticket_links_within_the_access(db: PgPool) {
    let c = catalogs(&db).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![c.brightfield]),
    )
    .await;
    let listed = c.admin.get("/api/assets").await;
    let id = |name: &str| {
        let asset = listed
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["name"] == name)
            .unwrap();
        Uuid::parse_str(asset["id"].as_str().unwrap()).unwrap()
    };
    let tag = id("TAG_BF_04");
    let brightfield = open_ticket(&c.admin, c.brightfield, &[c.laptop, tag, id("SRV-BF-01")]).await;
    let other = open_ticket(&c.admin, c.brightfield, &[id("PR-BF-01")]).await;
    let none = open_ticket(&c.admin, c.brightfield, &[]).await;
    let oakmont = open_ticket(&c.admin, c.oakmont, &[c.oakmont_computer]).await;
    succeeds(
        &c.admin,
        "POST",
        &format!("/api/assets/{tag}/retire"),
        Value::Null,
    )
    .await;

    for agent in [&limited, &c.admin] {
        for (query, found) in [
            (
                format!("ticket={brightfield}"),
                &["LT-BF-01", "SRV-BF-01"][..],
            ),
            (
                format!("ticket={brightfield}&include_retired=true"),
                &["LT-BF-01", "SRV-BF-01", "TAG_BF_04"],
            ),
            (
                format!("ticket={brightfield}&addon=watchtower"),
                &["SRV-BF-01"],
            ),
            (format!("ticket=%20{other}%20"), &["PR-BF-01"]),
            (format!("ticket={none}"), &[]),
        ] {
            assert_eq!(c.names(agent, &format!("?{query}")).await, found, "{query}");
        }
    }
    assert_eq!(
        c.names(&c.admin, &format!("?ticket={oakmont}")).await,
        ["PC-OM-02"]
    );
    let outside = limited
        .call("GET", &format!("/api/assets?ticket={oakmont}"), None)
        .await;
    assert_eq!(outside, (StatusCode::OK, json!([])));
    assert_eq!(
        outside,
        limited.call("GET", "/api/assets?ticket=999999", None).await
    );
}

/// A malformed id, in the address or in a filter, or a malformed choice of retired assets is a bad
/// request that says what is wrong.
#[sqlx::test]
async fn malformed_ids_and_filters_are_bad_requests(db: PgPool) {
    let agent = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    for (query, why) in [
        ("customer=Brightfield", "Customer must be a customer's id."),
        ("site=12", "Site must be a site's id."),
        ("kind=laptop", "Kind must be a kind's id."),
        ("ticket=%2312", "Ticket must be a ticket's number."),
        (
            "include_retired=yes",
            "The filter include_retired must be true or false.",
        ),
    ] {
        assert_eq!(
            agent
                .call("GET", &format!("/api/assets?{query}"), None)
                .await,
            (StatusCode::BAD_REQUEST, json!({"error": why})),
            "{query}"
        );
    }
    let (status, _) = agent.call("GET", "/api/assets/PC-BF-01", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
