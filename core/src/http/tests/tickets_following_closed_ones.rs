//! A message on a closed ticket, received by e-mail or written in the portal, opens a new ticket
//! that follows the closed one (docs/domain-rules.md, "Tickets" and "Portal"): agents read which
//! on the new ticket, as far as their customer access lets them, and the closed ticket stays as it
//! was. Tickets opened any other way follow none. Writing in the portal is in `portal_messages`.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_messages::e_mail;
use super::{Client, addon, agent_with};
use crate::addons::{TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// The Message-ID of the message that opened Ada's printer ticket.
const PRINTER_JAMS: &str = "printer@brightfield.test";

/// Brightfield with Ada, whose ticket "Printer jams" an agent closed; Oakmont with Otto.
struct Desk {
    agent: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    ada: Uuid,
    otto: Uuid,
    closed: i64,
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    let closed = testing::ticket(db, brightfield, Some(ada), PRINTER_JAMS).await;
    let agent = Client::new(db).await;
    let (status, answer) = agent
        .call(
            "PUT",
            &format!("/api/tickets/{closed}/state"),
            Some(json!({"state": "closed"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    Desk {
        agent,
        brightfield,
        oakmont,
        ada,
        otto,
        closed,
    }
}

/// An e-mail answering the closed ticket opens a new ticket of the sender's, which follows the
/// closed one, by its number and title; the closed ticket stays as it was, following none. Add-ons
/// read it on the new ticket as agents with access to every customer do.
#[sqlx::test]
async fn an_e_mail_on_a_closed_ticket_opens_one_that_follows_it(db: PgPool) {
    let desk = desk(&db).await;
    let closed = desk.closed;
    let was = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(was["follows"], Value::Null);

    let new = e_mail(
        &db,
        "ada@brightfield.test",
        "Ada Fenwright",
        &format!("Re: Printer jams [#{closed}]"),
        Some(&format!("<{PRINTER_JAMS}>")),
    )
    .await;
    assert_ne!(new, closed);

    let opened = desk.agent.get(&format!("/api/tickets/{new}")).await;
    assert_eq!(
        opened["follows"],
        json!({"number": closed, "title": "Printer jams"})
    );
    assert_eq!(opened["requester"]["id"], desk.ada.to_string());
    // All the same but Ada's count of tickets, the new one being hers too.
    let mut is = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(is["requester"]["ticket_count"], 2);
    is["requester"]["ticket_count"] = was["requester"]["ticket_count"].clone();
    assert_eq!(is, was, "the closed ticket changed");

    let reader = addon(&db, &desk.agent, "reader", &[TICKETS_READ]).await;
    let read = reader.get(&format!("/api/addon/tickets/{new}")).await;
    assert_eq!(read["follows"], opened["follows"]);
}

/// Replies are recognised by their headers, not by the sender: Otto, of Oakmont, answering
/// Brightfield's closed ticket opens a ticket of Oakmont's, which follows it. An agent with access
/// to Oakmont only reads the closed ticket's number there, not its title, and does not find the
/// closed ticket itself.
#[sqlx::test]
async fn a_followed_ticket_outside_the_access_shows_its_number_only(db: PgPool) {
    let desk = desk(&db).await;
    let closed = desk.closed;
    let new = e_mail(
        &db,
        "otto@oakmont.test",
        "Otto Vale",
        "Re: Printer jams",
        Some(&format!("<{PRINTER_JAMS}>")),
    )
    .await;

    let opened = desk.agent.get(&format!("/api/tickets/{new}")).await;
    assert_eq!(opened["customer"]["id"], desk.oakmont.to_string());
    assert_eq!(opened["requester"]["id"], desk.otto.to_string());
    assert_eq!(
        opened["follows"],
        json!({"number": closed, "title": "Printer jams"})
    );

    let nina = agent_with(
        &db,
        "nina@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![desk.oakmont]),
    )
    .await;
    let seen = nina.get(&format!("/api/tickets/{new}")).await;
    assert_eq!(seen["follows"], json!({"number": closed, "title": null}));
    let (status, _) = nina
        .call("GET", &format!("/api/tickets/{closed}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let bruno = agent_with(
        &db,
        "bruno@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![desk.brightfield, desk.oakmont]),
    )
    .await;
    let seen = bruno.get(&format!("/api/tickets/{new}")).await;
    assert_eq!(seen["follows"]["title"], "Printer jams");
}

/// A ticket opened by a new e-mail, by hand, in the portal, by an add-on or from the inbox follows
/// none, even when its requester has a closed ticket; a reply on a ticket that is not closed opens
/// nothing and the ticket follows none either.
#[sqlx::test]
async fn tickets_opened_any_other_way_follow_none(db: PgPool) {
    let desk = desk(&db).await;
    let follows = async |number: i64| -> Value {
        desk.agent.get(&format!("/api/tickets/{number}")).await["follows"].clone()
    };
    let created = async |client: &Client, uri: &str, body: Value| -> i64 {
        let (status, answer) = client.call("POST", uri, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{uri}: {answer}");
        answer["number"].as_i64().unwrap()
    };

    let by_e_mail = e_mail(&db, "ada@brightfield.test", "Ada", "Scanner offline", None).await;
    let reply = e_mail(
        &db,
        "ada@brightfield.test",
        "Ada",
        "Re: Printer jams",
        Some(&format!("<{PRINTER_JAMS}>")),
    )
    .await;
    let answered = testing::ticket(
        &db,
        desk.brightfield,
        Some(desk.ada),
        "open@brightfield.test",
    )
    .await;
    let on_an_open_one = e_mail(
        &db,
        "ada@brightfield.test",
        "Ada",
        "Re: Printer jams",
        Some("<open@brightfield.test>"),
    )
    .await;
    assert_eq!(on_an_open_one, answered);
    let by_hand = created(
        &desk.agent,
        "/api/tickets",
        json!({"customer_id": desk.brightfield, "title": "Called about the VPN",
               "requester_email": "ada@brightfield.test"}),
    )
    .await;
    let (status, topic) = desk
        .agent
        .call(
            "POST",
            "/api/topics",
            Some(json!({"names": {"en": "Account", "it": "Account"}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{topic}");
    let in_the_portal = created(
        &Client::requester(&db, "ada@brightfield.test").await,
        "/api/portal/tickets",
        json!({"title": "Locked out", "message": "The account is locked.",
               "topic_id": topic["id"]}),
    )
    .await;
    let by_an_addon = created(
        &addon(&db, &desk.agent, "watchtower", &[TICKETS_WRITE]).await,
        "/api/addon/tickets",
        json!({"customer_id": desk.brightfield, "title": "SRV-01: disk full",
               "description": "Seen at 03:10."}),
    )
    .await;
    let waiting = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let from_the_inbox = created(
        &desk.agent,
        &format!("/api/inbox/{waiting}/ticket"),
        json!({"customer_id": desk.brightfield}),
    )
    .await;

    assert_eq!(
        follows(reply).await,
        json!({"number": desk.closed, "title": "Printer jams"}),
        "only a message on a closed ticket opens one that follows it"
    );
    for (way, number) in [
        ("a new e-mail", by_e_mail),
        ("a reply on an open ticket", answered),
        ("by hand", by_hand),
        ("in the portal", in_the_portal),
        ("by an add-on", by_an_addon),
        ("from the inbox", from_the_inbox),
        ("the closed ticket", desk.closed),
    ] {
        assert_eq!(follows(number).await, Value::Null, "{way}");
    }
}
