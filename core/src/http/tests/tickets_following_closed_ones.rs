//! A message on a closed ticket, received by e-mail or written in the portal, opens a new ticket
//! that follows the closed one, and so does a ticket an agent opens from such a message waiting in
//! the inbox (docs/domain-rules.md, "Tickets" and "Portal"): agents read which on the new ticket,
//! and on the closed one which tickets follow it, as far as their customer access lets them; the
//! closed ticket stays as it was otherwise. Tickets opened any other way follow none. Writing in
//! the portal is in `portal_messages`.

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
/// closed one, by its number and title; the closed ticket, following none, stays as it was but for
/// saying that the new one follows it. Add-ons read both as agents with access to every customer
/// do.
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
    // All the same but Ada's count of tickets, the new one being hers too, and who follows it.
    assert_eq!(was["followed_by"], json!([]));
    let mut is = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(is["requester"]["ticket_count"], 2);
    assert_eq!(
        is["followed_by"],
        json!([{"number": new, "title": format!("Re: Printer jams [#{closed}]")}])
    );
    is["requester"]["ticket_count"] = was["requester"]["ticket_count"].clone();
    is["followed_by"] = was["followed_by"].clone();
    assert_eq!(is, was, "the closed ticket changed");
    assert_eq!(opened["followed_by"], json!([]));

    let reader = addon(&db, &desk.agent, "reader", &[TICKETS_READ]).await;
    let read = reader.get(&format!("/api/addon/tickets/{new}")).await;
    assert_eq!(read["follows"], opened["follows"]);
    let read = reader.get(&format!("/api/addon/tickets/{closed}")).await;
    assert_eq!(
        read["followed_by"],
        json!([{"number": new, "title": format!("Re: Printer jams [#{closed}]")}])
    );
}

/// The closed ticket lists every ticket that follows it, newest first: links for those within the
/// agent's customer access, the number alone for the others, as on the ticket that follows. The
/// requester's portal shows none of it, on the closed ticket as on the new one.
#[sqlx::test]
async fn a_closed_ticket_lists_the_tickets_that_follow_it_newest_first(db: PgPool) {
    let desk = desk(&db).await;
    let closed = desk.closed;
    let reply = format!("<{PRINTER_JAMS}>");
    let first = e_mail(
        &db,
        "ada@brightfield.test",
        "Ada",
        "Jams again",
        Some(&reply),
    )
    .await;
    let of_oakmont = e_mail(&db, "otto@oakmont.test", "Otto", "Ours too", Some(&reply)).await;
    let last = e_mail(
        &db,
        "ada@brightfield.test",
        "Ada",
        "Still jams",
        Some(&reply),
    )
    .await;

    let read = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(
        read["followed_by"],
        json!([
            {"number": last, "title": "Still jams"},
            {"number": of_oakmont, "title": "Ours too"},
            {"number": first, "title": "Jams again"},
        ])
    );

    let lia = agent_with(
        &db,
        "lia@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![desk.brightfield]),
    )
    .await;
    let seen = lia.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(
        seen["followed_by"],
        json!([
            {"number": last, "title": "Still jams"},
            {"number": of_oakmont, "title": null},
            {"number": first, "title": "Jams again"},
        ])
    );
    let (status, _) = lia
        .call("GET", &format!("/api/tickets/{of_oakmont}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let ada = Client::requester(&db, "ada@brightfield.test").await;
    for number in [closed, first] {
        let portal = ada.get(&format!("/api/portal/tickets/{number}")).await;
        assert_eq!(portal["number"], number, "{portal}");
        assert_eq!(portal.get("followed_by"), None, "{portal}");
        assert_eq!(portal.get("follows"), None, "{portal}");
    }
}

/// Routes an e-mail from `from`, with `subject`, answering `in_reply_to` when given, which must
/// wait in the inbox; the inbox message, as `agent` finds it there.
async fn waiting(
    db: &PgPool,
    agent: &Client,
    from: &str,
    subject: &str,
    in_reply_to: Option<&str>,
) -> Uuid {
    let reply = in_reply_to.map_or(String::new(), |id| format!("In-Reply-To: {id}\r\n"));
    let raw = format!(
        "From: {from}\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <{}@mail.test>\r\n\
         {reply}Subject: {subject}\r\n\r\nWritten by e-mail.\r\n",
        Uuid::new_v4()
    );
    let mut tx = db.begin().await.unwrap();
    let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let routed = crate::mail::route(&mut tx, &crate::clock::Clock::system(), &incoming)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(routed, crate::mail::Routed::Inbox, "{subject}");
    let inbox = agent.get("/api/inbox").await;
    let found = inbox
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["subject"] == subject)
        .unwrap_or_else(|| panic!("{subject} is not in the inbox: {inbox}"));
    found["id"].as_str().unwrap().parse().unwrap()
}

/// A message answering the closed ticket that waits in the inbox, its sender unidentified or a
/// requester who departed, makes the ticket an agent opens from it follow the closed ticket, for
/// whichever customer the agent opens it, as a routed one would; the closed ticket lists it. One
/// answering a ticket that is not closed, or no ticket, opens a ticket that follows none.
#[sqlx::test]
async fn a_ticket_opened_from_an_inbox_message_on_a_closed_ticket_follows_it(db: PgPool) {
    let desk = desk(&db).await;
    let closed = desk.closed;
    let reply = format!("<{PRINTER_JAMS}>");
    let open = testing::ticket(
        &db,
        desk.brightfield,
        Some(desk.ada),
        "open@brightfield.test",
    )
    .await;
    let from_a_guest = waiting(
        &db,
        &desk.agent,
        "guest@elsewhere.test",
        "Fwd: Printer jams",
        Some(&reply),
    )
    .await;
    crate::requesters::depart(&db, desk.ada).await.unwrap();
    let from_ada_departed = waiting(
        &db,
        &desk.agent,
        "ada@brightfield.test",
        "Re: Printer jams",
        Some(&reply),
    )
    .await;
    let on_an_open_one = waiting(
        &db,
        &desk.agent,
        "ada@brightfield.test",
        "Re: Scanner",
        Some("<open@brightfield.test>"),
    )
    .await;
    let on_none = waiting(&db, &desk.agent, "guest@elsewhere.test", "Hello", None).await;

    let opened = async |message: Uuid, customer: Uuid| -> Value {
        let (status, answer) = desk
            .agent
            .call(
                "POST",
                &format!("/api/inbox/{message}/ticket"),
                Some(json!({"customer_id": customer})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
        let number = answer["number"].as_i64().unwrap();
        desk.agent.get(&format!("/api/tickets/{number}")).await
    };
    let guest_s = opened(from_a_guest, desk.brightfield).await;
    let ada_s = opened(from_ada_departed, desk.oakmont).await;
    let on_an_open_one = opened(on_an_open_one, desk.oakmont).await;
    let on_none = opened(on_none, desk.brightfield).await;

    let followed = json!({"number": closed, "title": "Printer jams"});
    assert_eq!(guest_s["follows"], followed);
    assert_eq!(ada_s["follows"], followed);
    assert_eq!(ada_s["customer"]["id"], desk.oakmont.to_string());
    assert_eq!(on_an_open_one["follows"], Value::Null, "answering #{open}");
    assert_eq!(on_none["follows"], Value::Null);
    let read = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(
        read["followed_by"],
        json!([
            {"number": ada_s["number"], "title": "Re: Printer jams"},
            {"number": guest_s["number"], "title": "Fwd: Printer jams"},
        ])
    );
}

/// The closed ticket each message in `api`'s inbox answers, by the message's subject, in the
/// inbox's order.
async fn answers_closed(api: &Client) -> Vec<(String, Value)> {
    let inbox = api.get("/api/inbox").await;
    inbox
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            let subject = m["subject"].as_str().unwrap().to_owned();
            (subject, m["answers_closed"].clone())
        })
        .collect()
}

/// A message waiting in the inbox gives the closed ticket it answers, before an agent opens a
/// ticket from it: that of the latest message among those it answers, as for the ticket opened,
/// also when the ticket was closed after the message came. One answering a ticket that is not
/// closed, whatever older closed ticket it names too, or no ticket gives none. The ticket opened
/// follows the one the inbox gave, or none.
#[sqlx::test]
async fn an_inbox_message_gives_the_closed_ticket_that_a_ticket_opened_from_it_follows(db: PgPool) {
    let desk = desk(&db).await;
    let agent = &desk.agent;
    let printer = format!("<{PRINTER_JAMS}>");
    let ticket =
        async |message_id: &str| testing::ticket(&db, desk.brightfield, None, message_id).await;
    ticket("open@brightfield.test").await;
    let closed_later = ticket("later@brightfield.test").await;
    // Everything from a departed requester waits in the inbox, answers to an open ticket too.
    crate::requesters::depart(&db, desk.ada).await.unwrap();

    // Of the tickets named, the last has the latest message.
    let closed_then_open = format!("{printer}\r\nReferences: {printer} <open@brightfield.test>");
    let open_then_later =
        "<open@brightfield.test>\r\nReferences: <open@brightfield.test> <later@brightfield.test>";
    let closed_then_later = format!("{printer}\r\nReferences: {printer} <later@brightfield.test>");
    let messages: [(&str, Option<&str>); 8] = [
        ("On a closed one", Some(printer.as_str())),
        ("On an open one", Some("<open@brightfield.test>")),
        ("On a closed, then an open one", Some(&closed_then_open)),
        ("On no ticket", Some("<unknown@brightfield.test>")),
        ("On nothing", None),
        ("On one closed later", Some("<later@brightfield.test>")),
        ("On an open, then one closed later", Some(open_then_later)),
        (
            "On a closed, then one closed later",
            Some(&closed_then_later),
        ),
    ];
    let mut waiting_messages = Vec::new();
    for (subject, answering) in messages {
        waiting_messages
            .push(waiting(&db, agent, "ada@brightfield.test", subject, answering).await);
    }
    let printer_jams = json!({"number": desk.closed, "title": "Printer jams"});
    // What the inbox gives, `later` for each message whose latest ticket is closed afterwards.
    let expected = |later: &Value| {
        let none = &Value::Null;
        let given = [&printer_jams, none, none, none, none, later, later, later];
        let subjects = messages.iter().map(|(subject, _)| subject.to_string());
        subjects.zip(given.into_iter().cloned()).collect::<Vec<_>>()
    };
    assert_eq!(answers_closed(agent).await, expected(&Value::Null));

    testing::set_state(&db, closed_later, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    let now = answers_closed(agent).await;
    let later = json!({"number": closed_later, "title": "Printer jams"});
    assert_eq!(now, expected(&later));
    for (message, (subject, answered)) in waiting_messages.into_iter().zip(now) {
        let (status, opened) = agent
            .call(
                "POST",
                &format!("/api/inbox/{message}/ticket"),
                Some(json!({"customer_id": desk.oakmont})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{subject}: {opened}");
        let ticket = agent
            .get(&format!("/api/tickets/{}", opened["number"]))
            .await;
        assert_eq!(ticket["follows"], answered, "{subject}");
    }
}

/// Otto and Olga, who departed from Oakmont, answer Brightfield's closed ticket: both messages
/// wait in the inbox, attributed to Oakmont. Nina, who sorts the inbox for Oakmont and Coldwater
/// only, opens a ticket of Coldwater from Otto's by hand, and from Olga's by accepting the
/// Assistant's proposal to: each follows the closed ticket, which she reads by its number only, in
/// the inbox as on the tickets, and does not find itself. A message from an unidentified sender
/// answering it is not in her inbox at all.
#[sqlx::test]
async fn tickets_opened_from_the_inbox_by_a_limited_agent_follow_a_closed_ticket_outside_the_access(
    db: PgPool,
) {
    let desk = desk(&db).await;
    let closed = desk.closed;
    let coldwater = testing::customer(&db, "Coldwater").await;
    let olga = testing::requester(&db, desk.oakmont, "olga@oakmont.test").await;
    for departed in [desk.otto, olga] {
        crate::requesters::depart(&db, departed).await.unwrap();
    }
    let reply = format!("<{PRINTER_JAMS}>");
    let by_hand = waiting(
        &db,
        &desk.agent,
        "otto@oakmont.test",
        "Re: Printer jams",
        Some(&reply),
    )
    .await;
    let by_proposal = waiting(
        &db,
        &desk.agent,
        "olga@oakmont.test",
        "Re: Printer jams again",
        Some(&reply),
    )
    .await;
    waiting(
        &db,
        &desk.agent,
        "guest@elsewhere.test",
        "Fwd: Printer jams",
        Some(&reply),
    )
    .await;
    let assistant = addon(&db, &desk.agent, "assistant", &["proposals:write"]).await;
    let (status, proposal) = assistant
        .call(
            "POST",
            "/api/addon/proposals",
            Some(
                json!({"message_id": by_proposal, "rationale": "Coldwater's printer.",
                        "content": {"kind": "triage", "action": "open_ticket",
                                    "customer_id": coldwater}}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proposal}");
    let nina = agent_with(
        &db,
        "nina@northgate.test",
        &[Permission::SortInbox, Permission::WorkTickets],
        &CustomerAccess::Only(vec![desk.oakmont, coldwater]),
    )
    .await;

    // The inbox gives her the same number, before; an agent with access to Brightfield too reads the
    // title.
    let gives = |ticket: Value| {
        ["Re: Printer jams", "Re: Printer jams again"].map(|s| (s.to_owned(), ticket.clone()))
    };
    assert_eq!(
        answers_closed(&nina).await,
        gives(json!({"number": closed, "title": null}))
    );
    let bruno = agent_with(
        &db,
        "bruno@northgate.test",
        &[],
        &CustomerAccess::Only(vec![desk.brightfield, desk.oakmont]),
    )
    .await;
    let read = gives(json!({"number": closed, "title": "Printer jams"}));
    assert_eq!(answers_closed(&bruno).await, read);

    let (status, opened) = nina
        .call(
            "POST",
            &format!("/api/inbox/{by_hand}/ticket"),
            Some(json!({"customer_id": coldwater})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let (status, accepted) = nina
        .call(
            "POST",
            &format!("/api/proposals/{}/accept", proposal["id"].as_str().unwrap()),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");

    for (way, number) in [
        ("by hand", &opened["number"]),
        ("by accepting the proposal", &accepted["ticket_number"]),
    ] {
        let seen = nina.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(seen["customer"]["id"], coldwater.to_string(), "{way}");
        assert_eq!(
            seen["follows"],
            json!({"number": closed, "title": null}),
            "{way}"
        );
    }
    let (status, _) = nina
        .call("GET", &format!("/api/tickets/{closed}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let read = desk.agent.get(&format!("/api/tickets/{closed}")).await;
    assert_eq!(
        read["followed_by"],
        json!([
            {"number": accepted["ticket_number"], "title": "Re: Printer jams again"},
            {"number": opened["number"], "title": "Re: Printer jams"},
        ])
    );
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

/// A ticket opened by a new e-mail, by hand, in the portal, by an add-on or from an inbox message
/// answering no ticket follows none, even when its requester has a closed ticket; a reply on a ticket that is not closed opens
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
