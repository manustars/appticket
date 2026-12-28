//! Tickets within the customer access (ADR 0012): for an agent limited to Brightfield, Oakmont's
//! tickets do not exist. The list, its filters and its search leave them out, and a ticket of
//! Oakmont, its draft and its assets' live details are not found as a ticket that does not exist.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::statistics_export::File;
use super::{Client, numbers, role_with};
use crate::clock::Clock;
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
    ada_ticket: i64,
    /// Oakmont's ticket, of Otto at the depot.
    otto_ticket: i64,
    otto: Uuid,
    depot: Uuid,
    limited_agent: Client,
    all_customers_agent: Client,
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
        ada_ticket: tickets[0],
        otto_ticket: tickets[1],
        otto: people[1].0,
        depot: people[1].1,
        limited_agent: agent_with(
            db,
            "lena@northgate.test",
            &CustomerAccess::Only(vec![brightfield]),
        )
        .await,
        all_customers_agent: agent_with(db, "omar@northgate.test", &CustomerAccess::All).await,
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
    // A deadline of each, past due and open, for the statistics.
    sqlx::query(
        "INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds, at_all_hours,
                                       due_at)
         SELECT id, 'solution', now() - interval '2 hours', 3600, true, now() - interval '1 hour'
         FROM tickets",
    )
    .execute(&db)
    .await
    .unwrap();
    // An asset of each, at the site of its requester.
    let kind = testing::asset_kind(&db, "Printer").await;
    sqlx::query(
        "WITH made AS (
             INSERT INTO assets (id, customer_id, kind_id, name, site_id)
             SELECT gen_random_uuid(), r.customer_id, $1, 'PRN-1', r.site_id
             FROM tickets t JOIN requesters r ON r.id = t.requester_id
             RETURNING id, customer_id
         )
         INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
         SELECT t.id, t.customer_id, made.id FROM tickets t JOIN made USING (customer_id)",
    )
    .bind(kind)
    .execute(&db)
    .await
    .unwrap();
    // And a first response.
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, author_id, from_address, to_address, subject,
                               body_text, created_at)
         SELECT gen_random_uuid(), t.id, 'outbound', a.id, 'helpdesk@helpdesk.test',
                r.address, 'Jams', 'Restart it.', t.created_at
         FROM tickets t JOIN requester_addresses r USING (requester_id)
         CROSS JOIN (SELECT id FROM agents LIMIT 1) a",
    )
    .execute(&db)
    .await
    .unwrap();
    // Each agent may read their own figures.
    let turned_on_by = t.all_customers_agent.agent;
    crate::figures_per_agent::switch(&db, &Clock::system(), turned_on_by, true, true)
        .await
        .unwrap();
    testing::let_tickets_change_past_the_core(&db).await;
    for agent in [&t.limited_agent, &t.all_customers_agent] {
        sqlx::query("UPDATE tickets SET assignee_id = $1")
            .bind(agent.agent)
            .execute(&db)
            .await
            .unwrap();
        // What of Oakmont's the agent finds: its ticket for an agent with access to all customers.
        let found_of_oakmont: Vec<i64> = if agent.agent == t.all_customers_agent.agent {
            vec![t.otto_ticket]
        } else {
            vec![]
        };
        let found = [vec![t.ada_ticket], found_of_oakmont.clone()].concat();
        assert_eq!(numbers(&agent.get("/api/tickets").await), found);
        for filter in [
            format!("customer={}", t.oakmont),
            format!("requester={}", t.otto),
            format!("site={}", t.depot),
            "q=Oakmont".to_owned(),
            "q=otto%40oakmont".to_owned(),
            format!("q=%23{}", t.otto_ticket),
            format!("q={}", t.otto_ticket),
            format!("q=%23{}&customer={}", t.otto_ticket, t.oakmont),
        ] {
            assert_eq!(
                numbers(&agent.get(&format!("/api/tickets?{filter}")).await),
                found_of_oakmont,
                "{filter}"
            );
        }
        // The statistics count what the list holds, today being when the tickets were opened.
        // Those of one agent tell no deadlines and no times.
        let of_agent = format!("agent={}", agent.agent);
        for (filter, tickets) in [
            (String::new(), &found),
            (format!("customer={}", t.oakmont), &found_of_oakmont),
            (of_agent.clone(), &found),
        ] {
            let overview = agent
                .get(&format!("/api/statistics/overview?{filter}"))
                .await;
            assert_eq!(overview["opened"]["value"], tickets.len(), "{filter}");
            assert_eq!(overview["open_now"]["tickets"], tickets.len(), "{filter}");
            let sla = agent.get(&format!("/api/statistics/sla?{filter}")).await;
            let times = agent.get(&format!("/api/statistics/times?{filter}")).await;
            if filter == of_agent {
                for figure in ["missed", "by_customer", "now", "missed_deadlines"] {
                    assert_eq!(sla[figure], Value::Null, "{figure}");
                }
                assert_eq!(times["first_response"], Value::Null);
            } else {
                assert_eq!(sla["missed"]["value"], tickets.len(), "{filter}");
                for list in ["/by_customer", "/now/tickets", "/missed_deadlines"] {
                    let listed = sla.pointer(list).and_then(Value::as_array).unwrap();
                    assert_eq!(listed.len(), tickets.len(), "{list} {filter}");
                }
                assert_eq!(sla["now"]["of"], tickets.len(), "{filter}");
                assert_eq!(
                    times["first_response"]["tickets"],
                    tickets.len(),
                    "{filter}"
                );
            }
            let customers = agent
                .get(&format!("/api/statistics/customers?{filter}"))
                .await;
            for list in ["/by_customer", "/requesters/requesters", "/assets/assets"] {
                let listed = customers.pointer(list).and_then(Value::as_array).unwrap();
                assert_eq!(listed.len(), tickets.len(), "{list} {filter}");
            }
            let team = agent.get(&format!("/api/statistics/team?{filter}")).await;
            assert_eq!(team["open_now"]["tickets"], tickets.len(), "{filter}");
            let own = &team["by_agent"]["agents"][0];
            assert_eq!(own["open_now"], tickets.len(), "{filter}");
            let file = File::of(agent, &filter).await;
            let mut listed = file.column("number");
            listed.sort_by_key(|number| number.parse::<i64>().unwrap());
            let mut expected = tickets.clone();
            expected.sort_unstable();
            let expected: Vec<_> = expected.iter().map(i64::to_string).collect();
            assert_eq!(listed, expected, "{filter}");
        }
        for filter in ["state=open", "assignee=me", "q=Printer"] {
            assert_eq!(
                numbers(&agent.get(&format!("/api/tickets?{filter}")).await),
                found,
                "{filter}"
            );
        }
        assert_eq!(
            numbers(
                &agent
                    .get(&format!("/api/tickets?customer={}", t.brightfield))
                    .await
            ),
            [t.ada_ticket]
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
            "INSERT INTO tickets (id, origin, customer_id, title, updated_at)
             SELECT gen_random_uuid(), 'agent', $1, 'Disk full', now() - $2::interval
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

    let limited = t.limited_agent.get("/api/tickets?q=disk").await;
    assert_eq!(limited.as_array().unwrap().len(), 200);
    assert_eq!(customers_listed(limited), ["Brightfield"]);
    let everyone = t.all_customers_agent.get("/api/tickets?q=disk").await;
    assert_eq!(everyone.as_array().unwrap().len(), 200);
    assert_eq!(customers_listed(everyone), ["Oakmont"]);
}

/// A number no ticket has.
const MISSING: i64 = 999_999;

/// The requests on a ticket's view, its draft and its assets' live details, by the ticket's
/// number, with the body of each.
fn requests_on(number: i64) -> [(&'static str, String, Option<Value>); 4] {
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
    for ((method, oakmont_path, body), (_, missing, _)) in requests_on(t.otto_ticket)
        .into_iter()
        .zip(requests_on(MISSING))
    {
        let refused = t
            .limited_agent
            .call(method, &oakmont_path, body.clone())
            .await;
        assert_eq!(refused.0, StatusCode::NOT_FOUND, "{method} {oakmont_path}");
        assert_eq!(
            refused,
            t.limited_agent.call(method, &missing, body.clone()).await,
            "{method} {oakmont_path}"
        );
        let (status, json) = t
            .all_customers_agent
            .call(method, &oakmont_path, body)
            .await;
        assert!(
            status.is_success(),
            "{method} {oakmont_path}: {status} {json}"
        );
    }
    for (method, brightfield_path, body) in requests_on(t.ada_ticket) {
        let (status, json) = t.limited_agent.call(method, &brightfield_path, body).await;
        assert!(
            status.is_success(),
            "{method} {brightfield_path}: {status} {json}"
        );
    }
    assert_eq!(
        t.limited_agent
            .get(&format!("/api/tickets/{}", t.ada_ticket))
            .await["customer"]["name"],
        "Brightfield"
    );
}

/// A draft on a ticket outside the access is neither saved nor read: the agent's draft there,
/// written while they had access, comes back as it was once they have access again.
#[sqlx::test]
async fn a_draft_on_a_ticket_outside_the_access_is_neither_saved_nor_read(db: PgPool) {
    let t = two_customers(&db).await;
    let admin = Client::new(&db).await;
    let lena = t.limited_agent.agent;
    let give = async |customers: &[Uuid]| {
        let (status, body) = admin
            .call(
                "PUT",
                &format!("/api/admin/agents/{lena}/customer-access"),
                Some(json!({"kind": "list", "customer_ids": customers})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    };
    let draft = format!("/api/tickets/{}/draft", t.otto_ticket);
    let save = async |body: &str| {
        t.limited_agent
            .call("PUT", &draft, Some(json!({"mode": "reply", "body": body})))
            .await
            .0
    };

    assert_eq!(save("Dear Otto,").await, StatusCode::NOT_FOUND);
    give(&[t.brightfield, t.oakmont]).await;
    assert_eq!(
        t.limited_agent.get(&draft).await,
        Value::Null,
        "nothing was saved"
    );
    assert_eq!(save("Dear Otto, the depot").await, StatusCode::NO_CONTENT);

    give(&[t.brightfield]).await;
    assert_eq!(
        t.limited_agent.call("GET", &draft, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(save("Overwritten").await, StatusCode::NOT_FOUND);
    assert_eq!(save("").await, StatusCode::NOT_FOUND, "nor removed");

    give(&[t.brightfield, t.oakmont]).await;
    assert_eq!(
        t.limited_agent.get(&draft).await["body"],
        "Dear Otto, the depot"
    );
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
        (t.brightfield, "SRV-01", "host-1042", t.ada_ticket),
        (t.oakmont, "SRV-02", "host-2042", t.otto_ticket),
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

    let (status, _) = t
        .limited_agent
        .call("GET", &live_details(t.otto_ticket), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(asked_for().is_empty());

    let brightfield_details = t.limited_agent.get(&live_details(t.ada_ticket)).await;
    assert!(
        !brightfield_details[0]["details"].is_null(),
        "{brightfield_details}"
    );
    assert_eq!(asked_for(), ["host-1042"]);

    let oakmont_details = t
        .all_customers_agent
        .get(&live_details(t.otto_ticket))
        .await;
    assert!(
        !oakmont_details[0]["details"].is_null(),
        "{oakmont_details}"
    );
    assert_eq!(asked_for(), ["host-2042"]);
}

/// An agent with access to no customer gets an empty list for every filter and search, not a
/// refusal, so the navigation's count of tickets, the length of that list, is zero; and no ticket
/// is found.
#[sqlx::test]
async fn an_agent_with_access_to_no_customer_gets_an_empty_list(db: PgPool) {
    let t = two_customers(&db).await;
    let no_customers_agent =
        agent_with(&db, "noor@northgate.test", &CustomerAccess::Only(vec![])).await;
    for filter in [
        String::new(),
        "?state=open".to_owned(),
        format!("?customer={}", t.brightfield),
        "?q=Printer".to_owned(),
        format!("?q={}", t.ada_ticket),
    ] {
        assert_eq!(
            no_customers_agent
                .get(&format!("/api/tickets{filter}"))
                .await,
            json!([]),
            "{filter}"
        );
    }
    let (status, _) = no_customers_agent
        .call("GET", &format!("/api/tickets/{}", t.ada_ticket), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
