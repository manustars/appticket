//! Actions on tickets within the customer access (ADR 0012): for an agent limited to Brightfield,
//! every action on a ticket of Oakmont, or of the help desk's own organization, is refused as on a
//! ticket that does not exist, before their role is looked at.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, address_refused, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// A number no ticket has.
const MISSING: i64 = 999_999;

/// Brightfield, Oakmont and the help desk's own organization, with a ticket each: Brightfield's
/// of Ada, its key requester, Oakmont's of Otto, and the help desk's a parent ticket tracking an
/// outage. Both customers have a computer and use the help desk's mail service. Two agents
/// limited to Brightfield, one whose role allows every action on tickets and one whose role allows
/// none, beside an agent with access to all customers whose role allows them all.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    help_desk: Uuid,
    /// Brightfield's ticket, of Ada.
    ada_ticket: i64,
    /// Oakmont's ticket, of Otto.
    otto_ticket: i64,
    /// The help desk's parent ticket.
    outage_parent: i64,
    brightfield_pc: Uuid,
    oakmont_pc: Uuid,
    mail: Uuid,
    limited_agent: Client,
    limited_agent_without_permissions: Client,
    all_customers_agent: Client,
}

/// Every permission an action on a ticket needs.
const ON_TICKETS: [Permission; 5] = [
    Permission::WorkTickets,
    Permission::Reply,
    Permission::OpenTickets,
    Permission::AssignTickets,
    Permission::MoveTickets,
];

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let help_desk = testing::help_desk(db).await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    let ada_ticket = testing::ticket(db, brightfield, Some(ada), "<ada@brightfield.test>").await;
    let otto_ticket = testing::ticket(db, oakmont, Some(otto), "<otto@oakmont.test>").await;
    crate::key_requesters::mark(db, ada, None).await.unwrap();
    let outage_parent = testing::ticket(db, help_desk, None, "<outage@northgate.test>").await;
    let brightfield_pc = testing::asset(db, brightfield, "Computer", "PC-BF-01").await;
    let oakmont_pc = testing::asset(db, oakmont, "Computer", "PC-OM-01").await;
    let mail = crate::catalog::create_service(db, "Mail", "")
        .await
        .unwrap();
    for customer in [brightfield, oakmont] {
        crate::catalog::use_service(db, mail, customer)
            .await
            .unwrap();
    }
    let on_tickets = role_with(db, "Support", &ON_TICKETS).await;
    let nothing = role_with(db, "No permissions", &[]).await;
    let only_brightfield = CustomerAccess::Only(vec![brightfield]);
    Desk {
        brightfield,
        oakmont,
        help_desk,
        ada_ticket,
        otto_ticket,
        outage_parent,
        brightfield_pc,
        oakmont_pc,
        mail,
        limited_agent: Client::with_access(
            db,
            "lena@northgate.test",
            on_tickets,
            &only_brightfield,
        )
        .await,
        limited_agent_without_permissions: Client::with_access(
            db,
            "rita@northgate.test",
            nothing,
            &only_brightfield,
        )
        .await,
        all_customers_agent: Client::with_role(db, "omar@northgate.test", on_tickets).await,
    }
}

/// The actions on a ticket, by the ticket's number, with the body of each: on Oakmont's ticket,
/// each is allowed for an agent with access to all customers, in this order, but those taken from
/// a parent ticket.
fn actions_on(number: i64, d: &Desk) -> Vec<(&'static str, String, Option<Value>)> {
    let on = |action: &str| format!("/api/tickets/{number}/{action}");
    vec![
        ("POST", on("notes"), Some(json!({"body": "Called back."}))),
        (
            "POST",
            on("replies"),
            Some(json!({"body": "Dear Otto, the printer is back.", "then": "resolved"})),
        ),
        ("PUT", on("state"), Some(json!({"state": "resolved"}))),
        ("PUT", on("priority"), Some(json!({"priority": "high"}))),
        ("PUT", on("topic"), Some(json!({"topic_id": null}))),
        (
            "PUT",
            on("draft"),
            Some(json!({"mode": "reply", "body": "Dear Otto,"})),
        ),
        // Taking the ticket, then giving it to someone else.
        (
            "PUT",
            on("assignee"),
            Some(json!({"agent_id": d.limited_agent.agent})),
        ),
        (
            "PUT",
            on("assignee"),
            Some(json!({"agent_id": d.all_customers_agent.agent})),
        ),
        (
            "PUT",
            on("parent"),
            Some(json!({"parent_number": d.outage_parent})),
        ),
        ("DELETE", on("parent"), None),
        (
            "POST",
            on("resolve-children"),
            Some(json!({"body": "Mail works again."})),
        ),
        (
            "POST",
            on("announcements"),
            Some(json!({"body": "Mail is down; we are on it."})),
        ),
        ("PUT", on(&format!("assets/{}", d.oakmont_pc)), None),
        ("DELETE", on(&format!("assets/{}", d.oakmont_pc)), None),
        ("PUT", on(&format!("services/{}", d.mail)), None),
        ("DELETE", on(&format!("services/{}", d.mail)), None),
        (
            "PUT",
            on("customer"),
            Some(json!({"customer_id": d.brightfield, "requester": "remove"})),
        ),
    ]
}

/// Whether the action at `path` is taken from a parent ticket.
fn from_a_parent(path: &str) -> bool {
    path.ends_with("/resolve-children") || path.ends_with("/announcements")
}

/// Every action on a ticket outside the access, Oakmont's or the help desk's parent ticket, is not
/// found with the very answer given for a ticket that does not exist, and changes nothing; for an
/// agent whose role allows none of them as well, while on Brightfield's ticket their role refuses
/// them.
#[sqlx::test]
async fn every_action_on_a_ticket_outside_the_access_is_not_found_as_on_one_that_does_not_exist(
    db: PgPool,
) {
    let d = desk(&db).await;
    let view = async |number: i64| {
        d.all_customers_agent
            .get(&format!("/api/tickets/{number}"))
            .await
    };
    let before = [view(d.otto_ticket).await, view(d.outage_parent).await];
    for agent in [&d.limited_agent, &d.limited_agent_without_permissions] {
        for outside in [d.otto_ticket, d.outage_parent] {
            for ((method, path, body), (_, missing, _)) in actions_on(outside, &d)
                .into_iter()
                .zip(actions_on(MISSING, &d))
            {
                let refused = agent.call(method, &path, body.clone()).await;
                assert_eq!(
                    refused.0,
                    StatusCode::NOT_FOUND,
                    "{method} {path}: {refused:?}"
                );
                assert_eq!(
                    refused,
                    agent.call(method, &missing, body).await,
                    "{method} {path}"
                );
            }
        }
    }
    assert_eq!(
        [view(d.otto_ticket).await, view(d.outage_parent).await],
        before,
        "nothing changed"
    );
    for (method, path, body) in actions_on(d.ada_ticket, &d) {
        let (status, json) = d
            .limited_agent_without_permissions
            .call(method, &path, body)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{method} {path}: {json}");
    }
}

/// An agent with access to all customers takes every action on Oakmont's ticket, and from the help
/// desk's parent ticket, as before, but giving Oakmont's ticket to Lena, who has no access to
/// Oakmont: a ticket is assigned only to an agent with access to its customer.
#[sqlx::test]
async fn an_agent_with_access_to_all_customers_acts_on_the_tickets_of_every_customer(db: PgPool) {
    let d = desk(&db).await;
    // Brightfield's ticket a child of the help desk's, for the actions taken from a parent.
    let (status, json) = d
        .all_customers_agent
        .call(
            "PUT",
            &format!("/api/tickets/{}/parent", d.ada_ticket),
            Some(json!({"parent_number": d.outage_parent})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let on_oakmont = actions_on(d.otto_ticket, &d)
        .into_iter()
        .filter(|(_, path, _)| !from_a_parent(path));
    let from_the_parent = actions_on(d.outage_parent, &d)
        .into_iter()
        .filter(|(_, path, _)| from_a_parent(path));
    let to_lena = Some(json!({"agent_id": d.limited_agent.agent}));
    for (method, path, body) in on_oakmont.chain(from_the_parent) {
        let is_to_lena = path.ends_with("/assignee") && body == to_lena;
        let (status, json) = d.all_customers_agent.call(method, &path, body).await;
        if is_to_lena {
            assert_eq!(status, StatusCode::CONFLICT, "{method} {path}: {json}");
        } else {
            assert!(status.is_success(), "{method} {path}: {status} {json}");
        }
    }
}

/// For an agent with access to all customers, an action on a ticket that does not exist is
/// refused by their role first, as before, while a limited agent gets "not found" first, as for a
/// ticket outside their access; so too opening a ticket for a customer that does not exist.
#[sqlx::test]
async fn only_a_limited_agent_is_told_first_that_a_ticket_does_not_exist(db: PgPool) {
    let d = desk(&db).await;
    let all_customers_agent_without_permissions = Client::with_role(
        &db,
        "aldo@northgate.test",
        role_with(&db, "Nothing on tickets", &[]).await,
    )
    .await;
    for (method, path, body) in actions_on(MISSING, &d) {
        // Assigning reads the ticket's assignee before the role, as it did.
        let first = if path.ends_with("/assignee") {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        let (status, json) = all_customers_agent_without_permissions
            .call(method, &path, body.clone())
            .await;
        assert_eq!(status, first, "{method} {path}: {json}");
        let (status, json) = d
            .limited_agent_without_permissions
            .call(method, &path, body)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {json}");
    }
    let new_ticket = Some(json!({"customer_id": Uuid::new_v4(), "title": "Printer jammed"}));
    for (agent, first) in [
        (
            &all_customers_agent_without_permissions,
            StatusCode::FORBIDDEN,
        ),
        (&d.limited_agent_without_permissions, StatusCode::NOT_FOUND),
    ] {
        let (status, json) = agent.call("POST", "/api/tickets", new_ticket.clone()).await;
        assert_eq!(status, first, "{json}");
    }
}

/// Opening a ticket by hand with the address of a requester of a customer outside the access is
/// refused as an address of "another customer", and the address of a requester who departed from
/// such a customer does not pass to the new ticket's requester. Agents who see that customer, with
/// access to all customers or to a list holding it, are told its name and take the departed
/// requester's address, as before.
#[sqlx::test]
async fn opening_a_ticket_with_an_address_of_a_customer_outside_the_access_names_another_customer(
    db: PgPool,
) {
    let d = desk(&db).await;
    let olga = testing::requester(&db, d.oakmont, "olga@oakmont.test").await;
    crate::requesters::depart(&db, olga).await.unwrap();
    let with_oakmont = Client::with_access(
        &db,
        "ines@northgate.test",
        role_with(&db, "Support of two", &ON_TICKETS).await,
        &CustomerAccess::Only(vec![d.brightfield, d.oakmont]),
    )
    .await;
    let open_with = |address: &str| {
        Some(json!({
            "customer_id": d.brightfield,
            "title": "Printer jammed",
            "requester_email": address,
        }))
    };
    let refused = |address: &str, owner: &str| {
        (
            StatusCode::CONFLICT,
            json!({"error": format!(
                "The address {address} already belongs to a requester of {owner}, and an address \
                 belongs to one requester."
            )}),
        )
    };

    for (agent, owner) in [
        (&d.limited_agent, "another customer"),
        (&with_oakmont, "Oakmont"),
        (&d.all_customers_agent, "Oakmont"),
    ] {
        assert_eq!(
            agent
                .call("POST", "/api/tickets", open_with("otto@oakmont.test"))
                .await,
            refused("otto@oakmont.test", owner)
        );
    }

    assert_eq!(
        d.limited_agent
            .call("POST", "/api/tickets", open_with("olga@oakmont.test"))
            .await,
        refused("olga@oakmont.test", "another customer")
    );
    let olga_page = format!("/api/requesters/{olga}");
    assert_eq!(
        d.all_customers_agent.get(&olga_page).await["addresses"],
        json!(["olga@oakmont.test"]),
        "stays with Oakmont's departed requester"
    );
    let (status, json) = with_oakmont
        .call("POST", "/api/tickets", open_with("olga@oakmont.test"))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(
        d.all_customers_agent.get(&olga_page).await["addresses"],
        json!([])
    );
}

/// On Brightfield's ticket, what an action links at its other end is not found when it is outside
/// the access, with the answer given for one that does not exist: Oakmont's computer, without its
/// name, and as a parent the help desk's parent ticket or Oakmont's ticket, while Brightfield's
/// computer is linked. Unlinking Oakmont's computer answers as for a computer that does not exist.
/// An agent with access to all customers gets what they got before.
#[sqlx::test]
async fn what_an_action_links_outside_the_access_is_not_found_as_what_does_not_exist(db: PgPool) {
    let d = desk(&db).await;
    let ada = |action: String| format!("/api/tickets/{}/{action}", d.ada_ticket);
    let nowhere = Uuid::new_v4();

    for method in ["PUT", "DELETE"] {
        let answer = d
            .limited_agent
            .call(method, &ada(format!("assets/{}", d.oakmont_pc)), None)
            .await;
        assert_eq!(
            answer,
            d.limited_agent
                .call(method, &ada(format!("assets/{nowhere}")), None)
                .await,
            "{method}"
        );
        assert!(!answer.1.to_string().contains("PC-OM-01"), "{answer:?}");
    }
    let (status, json) = d
        .limited_agent
        .call("PUT", &ada(format!("assets/{}", d.oakmont_pc)), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, json) = d
        .all_customers_agent
        .call("PUT", &ada(format!("assets/{}", d.oakmont_pc)), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(
        json["error"].as_str().unwrap().contains("PC-OM-01"),
        "{json}"
    );
    let (status, json) = d
        .limited_agent
        .call("PUT", &ada(format!("assets/{}", d.brightfield_pc)), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        d.limited_agent
            .get(&format!("/api/tickets/{}", d.ada_ticket))
            .await["assets"][0]["name"],
        "PC-BF-01"
    );

    let attach = |parent: i64| Some(json!({"parent_number": parent}));
    let attached_to_none = d
        .limited_agent
        .call("PUT", &ada("parent".into()), attach(MISSING))
        .await;
    assert_eq!(attached_to_none.0, StatusCode::NOT_FOUND);
    for parent in [d.outage_parent, d.otto_ticket] {
        assert_eq!(
            d.limited_agent
                .call("PUT", &ada("parent".into()), attach(parent))
                .await,
            attached_to_none,
            "{parent}"
        );
    }
    let (status, _) = d
        .all_customers_agent
        .call("PUT", &ada("parent".into()), attach(d.otto_ticket))
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "not a ticket of the help desk"
    );
    let (status, json) = d
        .all_customers_agent
        .call("PUT", &ada("parent".into()), attach(d.outage_parent))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    // Detaching writes on the parent too: refused as a ticket that does not exist.
    let detached = d
        .limited_agent
        .call("DELETE", &ada("parent".into()), None)
        .await;
    assert_eq!(
        detached,
        d.limited_agent
            .call("GET", &format!("/api/tickets/{MISSING}"), None)
            .await
    );
    assert_eq!(
        d.all_customers_agent
            .get(&format!("/api/tickets/{}", d.ada_ticket))
            .await["parent"]["number"],
        d.outage_parent,
        "still attached"
    );

    // With access to the help desk's own organization too, the parent is within it.
    let with_help_desk = Client::with_access(
        &db,
        "hana@northgate.test",
        role_with(&db, "Support and outages", &ON_TICKETS).await,
        &CustomerAccess::Only(vec![d.brightfield, d.help_desk]),
    )
    .await;
    for (method, body) in [("DELETE", None), ("PUT", attach(d.outage_parent))] {
        let (status, json) = with_help_desk
            .call(method, &ada("parent".into()), body)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{method}: {json}");
    }
}

/// A ticket is opened by hand only for a customer within the access, the only ones the new ticket
/// page offers: for Oakmont it is not found as for a customer that does not exist, also for an
/// agent whose role does not allow opening tickets, who is refused that for Brightfield. An agent
/// with access to all customers opens one for Oakmont.
#[sqlx::test]
async fn a_ticket_is_opened_by_hand_only_for_a_customer_within_the_access(db: PgPool) {
    let d = desk(&db).await;
    let new_ticket = |customer: Uuid| {
        Some(json!({
            "customer_id": customer,
            "title": "Printer jammed",
            "requester_email": "olga@oakmont.test",
        }))
    };
    let oakmont_tickets = async || {
        d.all_customers_agent
            .get(&format!("/api/tickets?customer={}", d.oakmont))
            .await
            .as_array()
            .unwrap()
            .len()
    };

    let offered = d.limited_agent.get("/api/customers").await;
    let names: Vec<&str> = offered
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Brightfield"]);

    for agent in [&d.limited_agent, &d.limited_agent_without_permissions] {
        let refused = agent
            .call("POST", "/api/tickets", new_ticket(d.oakmont))
            .await;
        assert_eq!(refused.0, StatusCode::NOT_FOUND, "{refused:?}");
        assert_eq!(
            refused,
            agent
                .call("POST", "/api/tickets", new_ticket(Uuid::new_v4()))
                .await
        );
    }
    assert_eq!(oakmont_tickets().await, 1, "none opened");
    let (status, json) = d
        .limited_agent_without_permissions
        .call("POST", "/api/tickets", new_ticket(d.brightfield))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{json}");

    let opened = async |agent: &Client, customer: Uuid| {
        let (status, json) = agent
            .call(
                "POST",
                "/api/tickets",
                Some(json!({"customer_id": customer, "title": "Printer jammed"})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
    };
    opened(&d.limited_agent, d.brightfield).await;
    opened(&d.all_customers_agent, d.oakmont).await;
    assert_eq!(oakmont_tickets().await, 2);
}

/// A ticket opened by hand registers a new requester under the rule of the customer's page: a
/// limited agent names a requester there already, or a new one at one of the customer's mail
/// domains, and is refused any other new address, with no ticket opened. An agent with access to
/// all customers opens it.
#[sqlx::test]
async fn a_ticket_by_hand_registers_a_new_address_only_at_the_customer_s_domains(db: PgPool) {
    let d = desk(&db).await;
    crate::customers::add_domain(&db, d.brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    let open = async |agent: &Client, requester: &str| {
        agent
            .call(
                "POST",
                "/api/tickets",
                Some(json!({
                    "customer_id": d.brightfield,
                    "title": "Printer jammed",
                    "requester_email": requester,
                })),
            )
            .await
    };
    let brightfield_tickets = async || {
        d.all_customers_agent
            .get(&format!("/api/tickets?customer={}", d.brightfield))
            .await
            .as_array()
            .unwrap()
            .len()
    };
    for requester in ["zoe@elsewhere.test", "zoe@oakmont.test"] {
        assert_eq!(open(&d.limited_agent, requester).await, address_refused());
    }
    assert_eq!(brightfield_tickets().await, 1, "none opened");

    for (agent, requester) in [
        (&d.limited_agent, "ada@brightfield.test"),
        (&d.limited_agent, "zoe@brightfield.test"),
        (&d.all_customers_agent, "zoe@elsewhere.test"),
        // A requester of the customer by now, whatever the address.
        (&d.limited_agent, "zoe@elsewhere.test"),
    ] {
        let (status, json) = open(agent, requester).await;
        assert_eq!(status, StatusCode::CREATED, "{requester}: {json}");
    }
    assert_eq!(brightfield_tickets().await, 5);
}
