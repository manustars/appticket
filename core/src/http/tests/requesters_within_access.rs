//! Requesters, sites and customers' details within the customer access (ADR 0012): for an agent
//! limited to Brightfield, Oakmont's requesters and sites do not exist, nothing of Oakmont changes
//! through them, and a refusal caused by an address or domain of Oakmont names "another customer".

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// What of one customer the requests reach: the customer, a requester with a twin of the same
/// customer to merge, a site, the requester's address and the customer's mail domain.
struct Side {
    customer: Uuid,
    name: &'static str,
    requester: Uuid,
    twin: Uuid,
    site: Uuid,
    address: &'static str,
    domain: &'static str,
}

/// Brightfield with Ada and her twin at the head office, and Oakmont with Otto and his twin at the
/// depot, each customer with its mail domain.
struct TwoCustomers {
    brightfield: Side,
    oakmont: Side,
}

async fn side(
    db: &PgPool,
    name: &'static str,
    domain: &'static str,
    address: &'static str,
    site: &str,
) -> Side {
    let customer = testing::customer(db, name).await;
    crate::customers::add_domain(db, customer, domain, &CustomerAccess::All)
        .await
        .unwrap();
    let site = crate::sites::create(db, customer, site, "Via dei Tigli 1")
        .await
        .unwrap();
    let requester = testing::requester(db, customer, address).await;
    let at_site = crate::requesters::RequesterDetails {
        site_id: Some(site),
        ..Default::default()
    };
    crate::requesters::update(db, requester, &at_site)
        .await
        .unwrap();
    let twin = testing::requester(db, customer, &format!("twin.{address}")).await;
    Side {
        customer,
        name,
        requester,
        twin,
        site,
        address,
        domain,
    }
}

async fn two_customers(db: &PgPool) -> TwoCustomers {
    TwoCustomers {
        brightfield: side(
            db,
            "Brightfield",
            "brightfield.test",
            "ada@brightfield.test",
            "Head office",
        )
        .await,
        oakmont: side(db, "Oakmont", "oakmont.test", "otto@oakmont.test", "Depot").await,
    }
}

/// A side of which nothing exists: ids nobody has, with Oakmont's address and domain.
fn missing() -> Side {
    Side {
        customer: Uuid::new_v4(),
        name: "Fernhill",
        requester: Uuid::new_v4(),
        twin: Uuid::new_v4(),
        site: Uuid::new_v4(),
        address: "otto@oakmont.test",
        domain: "oakmont.test",
    }
}

/// Signed in with a role that has `permissions` and the customer access `access`.
async fn agent_with(
    db: &PgPool,
    email: &str,
    permissions: &[Permission],
    access: &CustomerAccess,
) -> Client {
    let role = role_with(db, &format!("Role of {email}"), permissions).await;
    Client::with_access(db, email, role, access).await
}

/// Every request on a customer's details, domains, sites, requesters, their addresses and key
/// requesters, with its body, in an order in which each succeeds for an agent who may make it.
fn requests_on(s: &Side) -> Vec<(&'static str, String, Option<Value>)> {
    let (r, c, site, domain) = (s.requester, s.customer, s.site, s.domain);
    vec![
        ("GET", format!("/api/requesters/{r}"), None),
        (
            "PUT",
            format!("/api/requesters/{r}"),
            Some(json!({"name": "Someone", "job_title": "Buyer", "site_id": site})),
        ),
        (
            "POST",
            format!("/api/requesters/{r}/addresses"),
            Some(json!({"address": format!("second@{domain}")})),
        ),
        (
            "DELETE",
            format!("/api/requesters/{r}/addresses/second%40{domain}"),
            None,
        ),
        (
            "PUT",
            format!("/api/requesters/{r}/key"),
            Some(json!({"contact_address": s.address})),
        ),
        ("DELETE", format!("/api/requesters/{r}/key"), None),
        ("POST", format!("/api/requesters/{r}/depart"), None),
        ("POST", format!("/api/requesters/{r}/bring-back"), None),
        (
            "POST",
            format!("/api/requesters/{r}/merge"),
            Some(json!({"requester_id": s.twin})),
        ),
        (
            "PUT",
            format!("/api/sites/{site}"),
            Some(json!({"name": "Main site", "address": "Via dei Tigli 2"})),
        ),
        (
            "POST",
            format!("/api/customers/{c}/sites"),
            Some(json!({"name": "Annex", "address": "Via dei Tigli 3"})),
        ),
        ("POST", format!("/api/sites/{site}/retire"), None),
        (
            "PUT",
            format!("/api/customers/{c}"),
            Some(json!({"name": s.name, "phone": "+39 0000 000000"})),
        ),
        (
            "POST",
            format!("/api/customers/{c}/domains"),
            Some(json!({"domain": format!("mail.{domain}")})),
        ),
        (
            "DELETE",
            format!("/api/customers/{c}/domains/mail.{domain}"),
            None,
        ),
        (
            "POST",
            format!("/api/customers/{c}/requesters"),
            Some(json!({"email": format!("new@{domain}")})),
        ),
    ]
}

/// What an agent with access to all customers sees of a customer and its requester.
async fn seen(admin: &Client, s: &Side) -> [Value; 2] {
    [
        admin.get(&format!("/api/customers/{}", s.customer)).await,
        admin.get(&format!("/api/requesters/{}", s.requester)).await,
    ]
}

/// A requester, a site or a customer outside the access is not found on every read and write,
/// with the very answer given for one that does not exist, whether the agent's role allows the
/// change or not; nothing of Oakmont changes. On Brightfield, a role without the permission is
/// still refused as forbidden.
#[sqlx::test]
async fn requesters_sites_and_customers_outside_the_access_are_not_found(db: PgPool) {
    let t = two_customers(&db).await;
    let admin = Client::new(&db).await;
    let before = seen(&admin, &t.oakmont).await;
    let brightfield_only = CustomerAccess::Only(vec![t.brightfield.customer]);
    for (email, permissions) in [
        ("lena@northgate.test", &[Permission::ManageCustomers][..]),
        ("rita@northgate.test", &[][..]),
    ] {
        let limited = agent_with(&db, email, permissions, &brightfield_only).await;
        for ((method, oakmont_uri, body), (_, missing_uri, missing_body)) in requests_on(&t.oakmont)
            .into_iter()
            .zip(requests_on(&missing()))
        {
            let refused = limited.call(method, &oakmont_uri, body).await;
            assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_uri}");
            assert_eq!(
                refused,
                limited.call(method, &missing_uri, missing_body).await,
                "{method} {oakmont_uri} by {email}"
            );
        }

        // Oakmont's requester or site named in a request on Brightfield's requester.
        let ada = t.brightfield.requester;
        for (uri, oakmont_body, missing_body) in [
            (
                format!("/api/requesters/{ada}/merge"),
                json!({"requester_id": t.oakmont.requester}),
                json!({"requester_id": Uuid::new_v4()}),
            ),
            (
                format!("/api/requesters/{ada}"),
                json!({"site_id": t.oakmont.site}),
                json!({"site_id": Uuid::new_v4()}),
            ),
        ] {
            let method = if uri.ends_with("/merge") {
                "POST"
            } else {
                "PUT"
            };
            assert_eq!(
                limited.call(method, &uri, Some(oakmont_body)).await,
                limited.call(method, &uri, Some(missing_body)).await,
                "{method} {uri} by {email}"
            );
        }
    }
    assert_eq!(seen(&admin, &t.oakmont).await, before, "Oakmont unchanged");

    let reader = agent_with(&db, "rita.b@northgate.test", &[], &brightfield_only).await;
    assert_eq!(
        reader
            .call(
                "GET",
                &format!("/api/requesters/{}", t.oakmont.requester),
                None
            )
            .await,
        (
            StatusCode::NOT_FOUND,
            json!({"error": "Requester not found."})
        )
    );
    for (method, uri, body) in requests_on(&t.brightfield) {
        let (status, json) = reader.call(method, &uri, body).await;
        let expected = if method == "GET" {
            StatusCode::OK
        } else {
            StatusCode::FORBIDDEN
        };
        assert_eq!(status, expected, "{method} {uri}: {json}");
    }
}

/// Within the access, a limited agent looks after their customer as an agent with access to all
/// customers looks after any: every read and change succeeds.
#[sqlx::test]
async fn customers_within_the_access_are_looked_after_as_before(db: PgPool) {
    let t = two_customers(&db).await;
    let manage = [Permission::ManageCustomers];
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &manage,
        &CustomerAccess::Only(vec![t.brightfield.customer]),
    )
    .await;
    let all_customers = agent_with(&db, "omar@northgate.test", &manage, &CustomerAccess::All).await;
    for (agent, side) in [(&limited, &t.brightfield), (&all_customers, &t.oakmont)] {
        for (method, uri, body) in requests_on(side) {
            let (status, json) = agent.call(method, &uri, body).await;
            assert!(status.is_success(), "{method} {uri}: {status} {json}");
        }
    }
}

/// The refusals of a domain or an address already registered: what an agent adding Oakmont's
/// domain to Brightfield, Otto's address as a requester of Brightfield and as an address of Ada
/// is told, in that order.
async fn refusals(agent: &Client, t: &TwoCustomers) -> [(StatusCode, Value); 3] {
    let (brightfield, ada) = (t.brightfield.customer, t.brightfield.requester);
    [
        agent
            .call(
                "POST",
                &format!("/api/customers/{brightfield}/domains"),
                Some(json!({"domain": "oakmont.test"})),
            )
            .await,
        agent
            .call(
                "POST",
                &format!("/api/customers/{brightfield}/requesters"),
                Some(json!({"email": "otto@oakmont.test"})),
            )
            .await,
        agent
            .call(
                "POST",
                &format!("/api/requesters/{ada}/addresses"),
                Some(json!({"address": "otto@oakmont.test"})),
            )
            .await,
    ]
}

/// A domain or an address of a customer outside the access is refused as registered on "another
/// customer"; agents who see that customer, with access to all customers or to a list holding
/// it, are told its name. The whole answer is compared, so that nothing else in it names it.
#[sqlx::test]
async fn a_refusal_names_another_customer_only_within_the_access(db: PgPool) {
    let t = two_customers(&db).await;
    let manage = [Permission::ManageCustomers];
    let (brightfield, oakmont) = (t.brightfield.customer, t.oakmont.customer);
    let refused = |customer: &str| {
        let address = format!(
            "The address otto@oakmont.test already belongs to a requester of {customer}, and an \
             address belongs to one requester."
        );
        [
            format!("The domain oakmont.test is already registered on {customer}."),
            address.clone(),
            address,
        ]
        .map(|error| (StatusCode::CONFLICT, json!({ "error": error })))
    };
    for (email, access, told) in [
        ("omar@northgate.test", CustomerAccess::All, "Oakmont"),
        (
            "ines@northgate.test",
            CustomerAccess::Only(vec![brightfield, oakmont]),
            "Oakmont",
        ),
        (
            "lena@northgate.test",
            CustomerAccess::Only(vec![brightfield]),
            "another customer",
        ),
    ] {
        let agent = agent_with(&db, email, &manage, &access).await;
        assert_eq!(refusals(&agent, &t).await, refused(told), "{email}");
    }
}

/// The address of a requester who departed from a customer outside the access does not pass to a
/// requester of the agent's customer, since that would change the other customer's requester: it
/// is refused as belonging to another customer, and stays where it is. An agent with access to all
/// customers passes it, as before.
#[sqlx::test]
async fn an_address_of_a_departed_requester_outside_the_access_stays_where_it_is(db: PgPool) {
    let t = two_customers(&db).await;
    let manage = [Permission::ManageCustomers];
    let (brightfield, ada, twin) = (
        t.brightfield.customer,
        t.brightfield.requester,
        t.oakmont.twin,
    );
    crate::requesters::depart(&db, twin).await.unwrap();
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &manage,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let refused = (
        StatusCode::CONFLICT,
        json!({"error": "The address twin.otto@oakmont.test already belongs to a requester of \
                         another customer, and an address belongs to one requester."}),
    );
    assert_eq!(
        limited
            .call(
                "POST",
                &format!("/api/customers/{brightfield}/requesters"),
                Some(json!({"email": "twin.otto@oakmont.test"})),
            )
            .await,
        refused
    );
    let to_ada = (
        format!("/api/requesters/{ada}/addresses"),
        Some(json!({"address": "twin.otto@oakmont.test"})),
    );
    assert_eq!(
        limited.call("POST", &to_ada.0, to_ada.1.clone()).await,
        refused
    );
    let admin = Client::new(&db).await;
    let twin_page = format!("/api/requesters/{twin}");
    assert_eq!(
        admin.get(&twin_page).await["addresses"],
        json!(["twin.otto@oakmont.test"])
    );

    let all_customers = agent_with(&db, "omar@northgate.test", &manage, &CustomerAccess::All).await;
    let (status, json) = all_customers.call("POST", &to_ada.0, to_ada.1).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(admin.get(&twin_page).await["addresses"], json!([]));
}
