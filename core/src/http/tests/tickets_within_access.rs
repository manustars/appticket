//! Tickets within the customer access (ADR 0012): for an agent limited to Brightfield, Oakmont's
//! tickets do not exist. The list, its filters and its search leave them out, and a ticket of
//! Oakmont, its draft and its assets' live details are not found as a ticket that does not exist.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, numbers, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing::{self, Answer, addon_at, fake_addon, live_details_answer, supplied_asset};

/// Signed in as an agent who works on tickets, with the customer access `access`.
async fn agent_with(db: &PgPool, email: &str, access: &CustomerAccess) -> Client {
    let support = role_with(
        db,
        &format!("Support of {email}"),
        &[Permission::WorkTickets, Permission::Reply],
    )
    .await;
    Client::with_access(db, email, support, access).await
}

/// Two customers with a requester, a site and a ticket each, the requester's ticket at the site,
/// and an agent limited to Brightfield beside one with access to all customers.
struct TwoCustomers {
    brightfield: Uuid,
    oakmont: Uuid,
    /// Brightfield's ticket, of Ada at the head office.
    ada_s: i64,
    /// Oakmont's ticket, of Otto at the depot.
    otto_s: i64,
    otto: Uuid,
    depot: Uuid,
    limited: Client,
    everyone_s: Client,
}

async fn two_customers(db: &PgPool) -> TwoCustomers {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let mut tickets = Vec::new();
    let mut people = Vec::new();
    for (customer, email, site) in [
        (brightfield, "ada@brightfield.test", "Head office"),
        (oakmont, "otto@oakmont.test", "Depot"),
    ] {
        let site = crate::sites::create(db, customer, site, "Via dei Tigli 1")
            .await
            .unwrap();
        let requester = testing::requester(db, customer, email).await;
        let at_site = crate::requesters::RequesterDetails {
            site_id: Some(site),
            ..Default::default()
        };
        crate::requesters::update(db, requester, &at_site)
            .await
            .unwrap();
        tickets.push(testing::ticket(db, customer, Some(requester), &format!("<{email}>")).await);
        people.push((requester, site));
    }
    TwoCustomers {
        brightfield,
        oakmont,
        ada_s: tickets[0],
        otto_s: tickets[1],
        otto: people[1].0,
        depot: people[1].1,
        limited: agent_with(
            db,
            "lena@northgate.test",
            &CustomerAccess::Only(vec![brightfield]),
        )
        .await,
        everyone_s: agent_with(db, "omar@northgate.test", &CustomerAccess::All).await,
    }
}

/// The list, every filter and the search cover only the customers within the access: another
/// customer's id, requester, site, name, a requester's address or a ticket number find nothing,
/// while an agent with access to all customers finds them as before.
#[sqlx::test]
async fn the_ticket_list_its_filters_and_its_search_cover_only_the_customers_within_the_access(
    db: PgPool,
) {
    let t = two_customers(&db).await;
    for agent in [&t.limited, &t.everyone_s] {
        sqlx::query("UPDATE tickets SET assignee_id = $1")
            .bind(agent.agent)
            .execute(&db)
            .await
            .unwrap();
        // What of Oakmont's the agent finds: its ticket for an agent with access to all customers.
        let oakmont_s: Vec<i64> = if agent.agent == t.everyone_s.agent {
            vec![t.otto_s]
        } else {
            vec![]
        };
        let with_brightfield_s = [vec![t.ada_s], oakmont_s.clone()].concat();
        assert_eq!(
            numbers(&agent.get("/api/tickets").await),
            with_brightfield_s
        );
        for filter in [
            format!("customer={}", t.oakmont),
            format!("requester={}", t.otto),
            format!("site={}", t.depot),
            "q=Oakmont".to_owned(),
            "q=otto%40oakmont".to_owned(),
            format!("q=%23{}", t.otto_s),
            format!("q={}", t.otto_s),
            format!("q=%23{}&customer={}", t.otto_s, t.oakmont),
        ] {
            assert_eq!(
                numbers(&agent.get(&format!("/api/tickets?{filter}")).await),
                oakmont_s,
                "{filter}"
            );
        }
        for filter in ["state=open", "assignee=me", "q=Printer"] {
            assert_eq!(
                numbers(&agent.get(&format!("/api/tickets?{filter}")).await),
                with_brightfield_s,
                "{filter}"
            );
        }
        assert_eq!(
            numbers(
                &agent
                    .get(&format!("/api/tickets?customer={}", t.brightfield))
                    .await
            ),
            [t.ada_s]
        );
    }
}

/// The list's limit is made of the tickets the agent sees: with more of Oakmont's tickets updated
/// since Brightfield's than the list holds, an agent limited to Brightfield still gets a full list
/// of Brightfield's, and an agent with access to all customers gets Oakmont's.
#[sqlx::test]
async fn the_limit_of_the_list_is_made_of_tickets_within_the_access(db: PgPool) {
    let t = two_customers(&db).await;
    for (customer, updated) in [(t.brightfield, "1 day"), (t.oakmont, "1 minute")] {
        sqlx::query(
            "INSERT INTO tickets (id, customer_id, title, updated_at)
             SELECT gen_random_uuid(), $1, 'Disk full', now() - $2::interval
             FROM generate_series(1, 250)",
        )
        .bind(customer)
        .bind(updated)
        .execute(&db)
        .await
        .unwrap();
    }
    let customers_listed = |list: Value| -> Vec<String> {
        let mut names: Vec<String> = list
            .as_array()
            .unwrap()
            .iter()
            .map(|ticket| ticket["customer_name"].as_str().unwrap().to_owned())
            .collect();
        names.dedup();
        names
    };

    let limited = t.limited.get("/api/tickets?q=disk").await;
    assert_eq!(limited.as_array().unwrap().len(), 200);
    assert_eq!(customers_listed(limited), ["Brightfield"]);
    let everyone = t.everyone_s.get("/api/tickets?q=disk").await;
    assert_eq!(everyone.as_array().unwrap().len(), 200);
    assert_eq!(customers_listed(everyone), ["Oakmont"]);
}

/// A number no ticket has.
const MISSING: i64 = 999_999;

/// The requests on a ticket's view, its draft and its assets' live details, by the ticket's
/// number, with the body of each.
fn reads_of(number: i64) -> [(&'static str, String, Option<Value>); 4] {
    [
        ("GET", format!("/api/tickets/{number}"), None),
        ("GET", format!("/api/tickets/{number}/draft"), None),
        (
            "PUT",
            format!("/api/tickets/{number}/draft"),
            Some(json!({"mode": "note", "body": "Check the depot's printer"})),
        ),
        (
            "GET",
            format!("/api/tickets/{number}/assets/live-details"),
            None,
        ),
    ]
}

/// A ticket of a customer outside the access is not found on its view, its draft and its assets'
/// live details, with the very answer given for a ticket that does not exist; the agent's own
/// customer's ticket and, for an agent with access to all customers, every ticket are found.
#[sqlx::test]
async fn a_ticket_outside_the_access_is_not_found_as_one_that_does_not_exist(db: PgPool) {
    let t = two_customers(&db).await;
    for ((method, oakmont_s, body), (_, missing, _)) in
        reads_of(t.otto_s).into_iter().zip(reads_of(MISSING))
    {
        let refused = t.limited.call(method, &oakmont_s, body.clone()).await;
        assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_s}");
        assert_eq!(
            refused,
            t.limited.call(method, &missing, body.clone()).await,
            "{method} {oakmont_s}"
        );
        let (status, json) = t.everyone_s.call(method, &oakmont_s, body).await;
        assert!(status.is_success(), "{method} {oakmont_s}: {status} {json}");
    }
    for (method, brightfield_s, body) in reads_of(t.ada_s) {
        let (status, json) = t.limited.call(method, &brightfield_s, body).await;
        assert!(
            status.is_success(),
            "{method} {brightfield_s}: {status} {json}"
        );
    }
    assert_eq!(
        t.limited.get(&format!("/api/tickets/{}", t.ada_s)).await["customer"]["name"],
        "Brightfield"
    );
}

/// A draft on a ticket outside the access is neither saved nor read: the agent's draft there,
/// written while they had access, comes back as it was once they have access again.
#[sqlx::test]
async fn a_draft_on_a_ticket_outside_the_access_is_neither_saved_nor_read(db: PgPool) {
    let t = two_customers(&db).await;
    let admin = Client::new(&db).await;
    let lena = t.limited.agent;
    let give = async |customers: &[Uuid]| {
        let (status, body) = admin
            .call(
                "PUT",
                &format!("/api/admin/agents/{lena}/customer-access"),
                Some(json!({"kind": "list", "customer_ids": customers})),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    };
    let draft = format!("/api/tickets/{}/draft", t.otto_s);
    let save = async |body: &str| {
        t.limited
            .call("PUT", &draft, Some(json!({"mode": "reply", "body": body})))
            .await
            .0
    };

    assert_eq!(save("Dear Otto,").await, StatusCode::NOT_FOUND);
    give(&[t.brightfield, t.oakmont]).await;
    assert_eq!(
        t.limited.get(&draft).await,
        Value::Null,
        "nothing was saved"
    );
    assert_eq!(save("Dear Otto, the depot").await, StatusCode::NO_CONTENT);

    give(&[t.brightfield]).await;
    assert_eq!(
        t.limited.call("GET", &draft, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(save("Overwritten").await, StatusCode::NOT_FOUND);
    assert_eq!(save("").await, StatusCode::NOT_FOUND, "nor removed");

    give(&[t.brightfield, t.oakmont]).await;
    assert_eq!(t.limited.get(&draft).await["body"], "Dear Otto, the depot");
}

/// The add-ons are not asked about the assets of a ticket outside the access: the live details of
/// Oakmont's ticket are not found for an agent limited to Brightfield before any add-on is asked,
/// while those of Brightfield's ticket, and for an agent with access to all customers those of
/// Oakmont's, are asked for and served.
#[sqlx::test]
async fn the_live_details_of_a_ticket_outside_the_access_are_not_asked_for(db: PgPool) {
    let (url, asked) = fake_addon(|_| Answer::Json(live_details_answer())).await;
    addon_at(&db, "watchtower", &url).await;
    let t = two_customers(&db).await;
    for (customer, name, reference, ticket) in [
        (t.brightfield, "SRV-01", "host-1042", t.ada_s),
        (t.oakmont, "SRV-02", "host-2042", t.otto_s),
    ] {
        let asset = supplied_asset(&db, customer, name, "watchtower", reference).await;
        crate::catalog::link_asset(&db, ticket, asset, true)
            .await
            .unwrap();
    }
    let asked_for = || -> Vec<String> {
        asked
            .lock()
            .unwrap()
            .drain(..)
            .map(|(reference, _)| reference)
            .collect()
    };
    let live_details = |number: i64| format!("/api/tickets/{number}/assets/live-details");

    let (status, _) = t.limited.call("GET", &live_details(t.otto_s), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(asked_for().is_empty());

    let brightfield_s = t.limited.get(&live_details(t.ada_s)).await;
    assert!(!brightfield_s[0]["details"].is_null(), "{brightfield_s}");
    assert_eq!(asked_for(), ["host-1042"]);

    let oakmont_s = t.everyone_s.get(&live_details(t.otto_s)).await;
    assert!(!oakmont_s[0]["details"].is_null(), "{oakmont_s}");
    assert_eq!(asked_for(), ["host-2042"]);
}

/// An agent with access to no customer gets an empty list for every filter and search, not a
/// refusal, so the navigation's count of tickets, the length of that list, is zero; and no ticket
/// is found.
#[sqlx::test]
async fn an_agent_with_access_to_no_customer_gets_an_empty_list(db: PgPool) {
    let t = two_customers(&db).await;
    let nobody_s = agent_with(&db, "noor@northgate.test", &CustomerAccess::Only(vec![])).await;
    for filter in [
        String::new(),
        "?state=open".to_owned(),
        format!("?customer={}", t.brightfield),
        "?q=Printer".to_owned(),
        format!("?q={}", t.ada_s),
    ] {
        assert_eq!(
            nobody_s.get(&format!("/api/tickets{filter}")).await,
            json!([]),
            "{filter}"
        );
    }
    let (status, _) = nobody_s
        .call("GET", &format!("/api/tickets/{}", t.ada_s), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
