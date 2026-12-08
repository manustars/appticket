//! Assets within the customer access (ADR 0012): for an agent limited to Brightfield, Oakmont's
//! assets, their live details and their link proposals do not exist, nothing of Oakmont's catalog
//! changes through them, the add-ons are not asked about Oakmont's assets, and no refusal about an
//! asset names Oakmont.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::supplied_assets::{Supplied, SuppliedDetails, supply};
use crate::testing::{self, Answer, addon_at, fake_addon, live_details_answer, supplied_asset};

/// A customer's catalog as the requests reach it: the customer, a requester and a site, a computer
/// entered by hand, a spare one to retire, a server the add-on watchtower supplied, to link by hand
/// into the spare one, and two open link proposals of watchtower on the computer, one to accept and
/// one to discard.
struct CatalogFixture {
    customer: Uuid,
    requester: Uuid,
    site: Uuid,
    computer: Uuid,
    spare: Uuid,
    server: Uuid,
    to_accept: Uuid,
    to_discard: Uuid,
}

/// Brightfield and Oakmont, each with its catalog, and the computer kind the installation has.
struct TwoCatalogs {
    brightfield: CatalogFixture,
    oakmont: CatalogFixture,
    computer_kind: Uuid,
}

/// An open link proposal of watchtower on the asset of `customer` called `name`: watchtower would
/// supply a computer with the same name under `reference`.
async fn link_proposal(db: &PgPool, customer: Uuid, name: &str, reference: &str) -> Uuid {
    let details = SuppliedDetails {
        kind: "Computer".to_owned(),
        name: name.to_owned(),
        serial_number: None,
        hardware_uuid: None,
        site: None,
    };
    match supply(db, "watchtower", customer, reference, &details)
        .await
        .unwrap()
    {
        Supplied::LinkProposed(proposal) => proposal.id,
        other => panic!("not proposed: {other:?}"),
    }
}

/// The customer called `name` with its catalog: the requester at `address`, the site called
/// `site`, and assets and references named after `prefix`, such as PC-BF-01 and host-BF. The add-on
/// watchtower is registered already.
async fn catalog_fixture(
    db: &PgPool,
    name: &str,
    address: &str,
    site: &str,
    prefix: &str,
) -> CatalogFixture {
    let customer = testing::customer(db, name).await;
    let site = crate::sites::create(db, customer, site, "Via dei Tigli 1")
        .await
        .unwrap();
    let requester = testing::requester(db, customer, address).await;
    let computer_name = format!("PC-{prefix}-01");
    let computer = testing::asset(db, customer, "Computer", &computer_name).await;
    let spare = testing::asset(db, customer, "Computer", &format!("PC-{prefix}-02")).await;
    let server = supplied_asset(
        db,
        customer,
        &format!("SRV-{prefix}-01"),
        "watchtower",
        &format!("host-{prefix}"),
    )
    .await;
    let to_accept = link_proposal(db, customer, &computer_name, &format!("pc-{prefix}-a")).await;
    let to_discard = link_proposal(db, customer, &computer_name, &format!("pc-{prefix}-b")).await;
    CatalogFixture {
        customer,
        requester,
        site,
        computer,
        spare,
        server,
        to_accept,
        to_discard,
    }
}

/// Brightfield's and Oakmont's catalogs, with the add-on watchtower at `addon_url`, a fake add-on
/// that reports on the server of each.
async fn two_catalogs(db: &PgPool, addon_url: &str) -> TwoCatalogs {
    addon_at(db, "watchtower", addon_url).await;
    TwoCatalogs {
        brightfield: catalog_fixture(
            db,
            "Brightfield",
            "ada@brightfield.test",
            "Head office",
            "BF",
        )
        .await,
        oakmont: catalog_fixture(db, "Oakmont", "otto@oakmont.test", "Depot", "OM").await,
        computer_kind: testing::asset_kind(db, "Computer").await,
    }
}

/// A catalog of which nothing exists: ids nobody has.
fn catalog_that_does_not_exist() -> CatalogFixture {
    CatalogFixture {
        customer: Uuid::new_v4(),
        requester: Uuid::new_v4(),
        site: Uuid::new_v4(),
        computer: Uuid::new_v4(),
        spare: Uuid::new_v4(),
        server: Uuid::new_v4(),
        to_accept: Uuid::new_v4(),
        to_discard: Uuid::new_v4(),
    }
}

/// Every request on a customer's assets, their live details and their link proposals, with its
/// body, in an order in which each succeeds for an agent who may make it.
fn requests_on(
    catalog: &CatalogFixture,
    computer_kind: Uuid,
) -> Vec<(&'static str, String, Option<Value>)> {
    let customer = catalog.customer;
    vec![
        ("GET", format!("/api/customers/{customer}/assets"), None),
        (
            "GET",
            format!("/api/customers/{customer}/assets/live-details"),
            None,
        ),
        (
            "GET",
            format!("/api/customers/{customer}/asset-link-proposals"),
            None,
        ),
        ("GET", format!("/api/assets/{}", catalog.computer), None),
        (
            "POST",
            format!("/api/customers/{customer}/assets"),
            Some(json!({"kind_id": computer_kind, "name": "PC-NEW"})),
        ),
        (
            "PUT",
            format!("/api/assets/{}", catalog.computer),
            Some(json!({"kind_id": computer_kind, "name": "Front desk PC",
                        "serial_number": "SN-0042", "site_id": catalog.site,
                        "holder_id": catalog.requester})),
        ),
        (
            "POST",
            format!("/api/assets/{}/link-into", catalog.server),
            Some(json!({"asset_id": catalog.spare})),
        ),
        (
            "POST",
            format!("/api/assets/{}/retire", catalog.spare),
            None,
        ),
        (
            "POST",
            format!("/api/asset-link-proposals/{}/discard", catalog.to_discard),
            None,
        ),
        (
            "POST",
            format!("/api/asset-link-proposals/{}/accept", catalog.to_accept),
            None,
        ),
    ]
}

/// What an agent with access to all customers sees of a customer's catalog.
async fn seen(admin: &Client, catalog: &CatalogFixture) -> [Value; 2] {
    let customer = catalog.customer;
    [
        admin
            .get(&format!("/api/customers/{customer}/assets"))
            .await,
        admin
            .get(&format!("/api/customers/{customer}/asset-link-proposals"))
            .await,
    ]
}

/// The assets, live details and link proposals of a customer outside the access are not found on
/// every read and write, with the very answer given for ones that do not exist, whether the
/// agent's role allows the change or not; nothing of Oakmont's catalog changes. On Brightfield, a
/// role without the permission reads the catalog and is still refused its changes as forbidden.
#[sqlx::test]
async fn assets_live_details_and_link_proposals_outside_the_access_are_not_found(db: PgPool) {
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    let catalogs = two_catalogs(&db, &url).await;
    let kind = catalogs.computer_kind;
    let admin = Client::new(&db).await;
    let before = seen(&admin, &catalogs.oakmont).await;
    let brightfield_only = CustomerAccess::Only(vec![catalogs.brightfield.customer]);
    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCatalog][..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        for ((method, oakmont_uri, body), (_, missing_uri, missing_body)) in
            requests_on(&catalogs.oakmont, kind)
                .into_iter()
                .zip(requests_on(&catalog_that_does_not_exist(), kind))
        {
            let refused = limited.call(method, &oakmont_uri, body).await;
            assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_uri}");
            assert_eq!(
                refused,
                limited.call(method, &missing_uri, missing_body).await,
                "{method} {oakmont_uri} by {email}"
            );
        }
    }
    assert_eq!(
        seen(&admin, &catalogs.oakmont).await,
        before,
        "Oakmont unchanged"
    );

    let reader = agent_with(&db, "rita.b@northgate.test", &[], &brightfield_only).await;
    for (method, uri, body) in requests_on(&catalogs.brightfield, kind) {
        let (status, json) = reader.call(method, &uri, body).await;
        let expected = if method == "GET" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(status, expected, "{method} {uri}: {json}");
    }
}

/// An agent with access to all customers whose role allows nothing gets the first answers they got
/// before on a catalog that does not exist: the assets and link proposals of a customer nobody has
/// are an empty list, its live details and an asset nobody has are not found, and every change is
/// refused by the role.
#[sqlx::test]
async fn agents_with_access_to_all_customers_get_the_first_answers_they_got_before(db: PgPool) {
    let kind = testing::asset_kind(&db, "Computer").await;
    let reader = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let mut answers = Vec::new();
    for (method, uri, body) in requests_on(&catalog_that_does_not_exist(), kind) {
        let (status, json) = reader.call(method, &uri, body).await;
        answers.push((
            method,
            status,
            if status == StatusCode::OK {
                json
            } else {
                Value::Null
            },
        ));
    }
    let refused_post = ("POST", StatusCode::FORBIDDEN, Value::Null);
    assert_eq!(
        answers,
        [
            ("GET", StatusCode::OK, json!([])),
            ("GET", StatusCode::NOT_FOUND, Value::Null),
            ("GET", StatusCode::OK, json!([])),
            ("GET", StatusCode::NOT_FOUND, Value::Null),
            refused_post.clone(),
            ("PUT", StatusCode::FORBIDDEN, Value::Null),
            refused_post.clone(),
            refused_post.clone(),
            refused_post.clone(),
            refused_post,
        ]
    );
}

/// Within the access, a limited agent looks after their customer's catalog as an agent with access
/// to all customers looks after any: every read and change succeeds.
#[sqlx::test]
async fn catalogs_within_the_access_are_looked_after_as_before(db: PgPool) {
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    let catalogs = two_catalogs(&db, &url).await;
    let manage = [Permission::ManageCatalog];
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &manage,
        &CustomerAccess::Only(vec![catalogs.brightfield.customer]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &manage, &CustomerAccess::All).await;
    for (agent, catalog) in [
        (&limited, &catalogs.brightfield),
        (&all_customers, &catalogs.oakmont),
    ] {
        for (method, uri, body) in requests_on(catalog, catalogs.computer_kind) {
            let (status, json) = agent.call(method, &uri, body).await;
            assert!(status.is_success(), "{method} {uri}: {status} {json}");
        }
    }
}

/// The add-ons are not asked about the assets of a customer outside the access: the live details
/// of Oakmont's assets are not found for an agent limited to Brightfield before any add-on is
/// asked, while those of Brightfield's, and for an agent with access to all customers those of
/// Oakmont's, are asked for and served.
#[sqlx::test]
async fn the_live_details_of_assets_outside_the_access_are_not_asked_for(db: PgPool) {
    let (url, asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    let catalogs = two_catalogs(&db, &url).await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(vec![catalogs.brightfield.customer]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &[], &CustomerAccess::All).await;
    let asked_for = || -> Vec<String> {
        asked
            .lock()
            .unwrap()
            .drain(..)
            .map(|(reference, _)| reference)
            .collect()
    };
    let live_details = |catalog: &CatalogFixture| {
        format!("/api/customers/{}/assets/live-details", catalog.customer)
    };

    let (status, _) = limited
        .call("GET", &live_details(&catalogs.oakmont), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(asked_for().is_empty());

    for (agent, catalog, reference) in [
        (&limited, &catalogs.brightfield, "host-BF"),
        (&all_customers, &catalogs.oakmont, "host-OM"),
    ] {
        let details = agent.get(&live_details(catalog)).await;
        assert_eq!(details[0]["asset_id"], json!(catalog.server), "{details}");
        assert!(!details[0]["details"].is_null(), "{details}");
        assert_eq!(asked_for(), [reference]);
    }
}

/// What a change to Brightfield's computer names of Oakmont is refused as what does not exist:
/// Otto as its holder, the depot as its site. Linking Oakmont's computer to Brightfield's ticket is
/// not found for an agent limited to Brightfield, as a computer that does not exist; an agent who
/// sees both customers, with a list holding them or with access to all customers, is told that it
/// belongs to "another customer" than the ticket's, which names the ticket's customer only.
#[sqlx::test]
async fn a_refusal_about_an_asset_of_another_customer_names_no_customer_outside_the_access(
    db: PgPool,
) {
    let (url, _) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    let catalogs = two_catalogs(&db, &url).await;
    let (brightfield, oakmont) = (&catalogs.brightfield, &catalogs.oakmont);
    let permissions = [Permission::ManageCatalog, Permission::WorkTickets];
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &permissions,
        &CustomerAccess::Only(vec![brightfield.customer]),
    )
    .await;

    let computer = format!("/api/assets/{}", brightfield.computer);
    let change = |holder: Uuid, site: Option<Uuid>| {
        Some(
            json!({"kind_id": catalogs.computer_kind, "name": "PC-BF-01",
                    "holder_id": holder, "site_id": site}),
        )
    };
    for (oakmont_change, missing_change) in [
        (
            change(oakmont.requester, None),
            change(Uuid::new_v4(), None),
        ),
        (
            change(brightfield.requester, Some(oakmont.site)),
            change(brightfield.requester, Some(Uuid::new_v4())),
        ),
    ] {
        let refused = limited.call("PUT", &computer, oakmont_change).await;
        assert_eq!(refused.0, StatusCode::CONFLICT, "{refused:?}");
        assert_eq!(
            refused,
            limited.call("PUT", &computer, missing_change).await
        );
    }

    let ticket = testing::ticket(&db, brightfield.customer, None, "<pc@brightfield.test>").await;
    let link = |asset: Uuid| format!("/api/tickets/{ticket}/assets/{asset}");
    let not_found = limited.call("PUT", &link(oakmont.computer), None).await;
    assert_eq!(not_found.0, StatusCode::NOT_FOUND);
    assert_eq!(
        not_found,
        limited.call("PUT", &link(Uuid::new_v4()), None).await
    );
    let another_customer = (
        StatusCode::CONFLICT,
        json!({"error": "The asset PC-OM-01 belongs to another customer than Brightfield."}),
    );
    for (email, access) in [
        (
            "ines@northgate.test",
            CustomerAccess::Only(vec![brightfield.customer, oakmont.customer]),
        ),
        ("omar@northgate.test", CustomerAccess::All),
    ] {
        let agent = agent_with(&db, email, &permissions, &access).await;
        assert_eq!(
            agent.call("PUT", &link(oakmont.computer), None).await,
            another_customer,
            "{email}"
        );
    }
}
