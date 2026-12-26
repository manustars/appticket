//! How a ticket came to be (docs/domain-rules.md, "Tickets"): from mail, from the portal, from an
//! add-on or opened by an agent by hand, set as it is opened by each way of opening one, never
//! changed, and filled at the upgrade for the tickets there are. Read on the ticket and on its row
//! of the ticket list, as agents read them.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_messages::e_mail;
use super::ticket_turns::{at, ticket_there_was};
use super::{ADA, Client, addon, agent_with};
use crate::addons::{PROPOSALS_WRITE, TICKETS_READ, TICKETS_WRITE};
use crate::customer_access::CustomerAccess;
use crate::testing;

/// The origin of ticket `number` as `agent` reads it on the ticket, once its row of the list says
/// the same.
async fn origin(agent: &Client, number: i64) -> Value {
    let ticket = agent.get(&format!("/api/tickets/{number}")).await;
    let list = agent.get("/api/tickets").await;
    let mut rows = list.as_array().unwrap().iter();
    let row = rows.find(|row| row["number"] == number).unwrap();
    assert_eq!(
        row["origin"], ticket["origin"],
        "the row of ticket {number}"
    );
    ticket["origin"].clone()
}

/// Sends `body` to `uri` as `client`, which opens a ticket; its number.
pub(super) async fn opened(client: &Client, uri: &str, body: Value) -> i64 {
    let answer = client.does("POST", uri, body, StatusCode::CREATED).await;
    answer["number"].as_i64().unwrap()
}

/// A message that waits in the inbox, with `headers` beside those it always has; its id.
pub(super) async fn waiting(db: &PgPool, agent: &Client, headers: &str) -> Uuid {
    let raw = format!(
        "To: helpdesk@helpdesk.test\r\nMessage-ID: <{}@mail.test>\r\n{headers}\r\n\r\nIt jams.\r\n",
        Uuid::new_v4()
    );
    let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let mut tx = db.begin().await.unwrap();
    let routed = crate::mail::route(&mut tx, &crate::clock::Clock::system(), &incoming)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(routed, crate::mail::Routed::Inbox, "{headers}");
    let inbox = agent.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1, "{inbox}");
    inbox[0]["id"].as_str().unwrap().parse().unwrap()
}

/// The number of the ticket `agent` opens for `customer` by accepting what `assistant` proposes on
/// the inbox message `message`.
pub(super) async fn proposed(
    agent: &Client,
    assistant: &Client,
    message: Uuid,
    customer: Uuid,
) -> i64 {
    let proposal = json!({
        "message_id": message,
        "content": {"kind": "triage", "action": "open_ticket", "customer_id": customer},
        "rationale": "The sender works there.",
    });
    let made = StatusCode::CREATED;
    assistant
        .does("POST", "/api/addon/proposals", proposal, made)
        .await;
    let inbox = agent.get("/api/inbox").await;
    let id = inbox[0]["proposal"]["id"].as_str().unwrap();
    let uri = format!("/api/proposals/{id}/accept");
    let accepted = agent.does("POST", &uri, json!({}), StatusCode::OK).await;
    accepted["ticket_number"].as_i64().unwrap()
}

/// A ticket Ada's e-mail opens comes from mail, and so does one an agent opens from a message in
/// the inbox, by hand or by accepting what an add-on proposes; one she opens in the portal comes
/// from the portal, one an add-on opens from an add-on, and one an agent opens from an agent, also
/// when it names a requester.
#[sqlx::test]
async fn every_way_of_opening_a_ticket_sets_its_origin(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::requester(&db, brightfield, ADA).await;

    let by_mail = e_mail(&db, ADA, "Ada Fenwright", "Printer jams", None).await;
    assert_eq!(origin(&agent, by_mail).await, "mail");

    let message = testing::inbox_message(&db, "guest@elsewhere.test").await;
    let uri = format!("/api/inbox/{message}/ticket");
    let from_the_inbox = opened(&agent, &uri, json!({"customer_id": brightfield})).await;
    assert_eq!(origin(&agent, from_the_inbox).await, "mail");

    let headers = format!("From: {ADA}\r\nAuto-Submitted: auto-replied\r\nSubject: Out of office");
    let message = waiting(&db, &agent, &headers).await;
    let uri = format!("/api/inbox/{message}/ticket");
    let automatic = opened(&agent, &uri, json!({"customer_id": brightfield})).await;
    assert_eq!(origin(&agent, automatic).await, "mail");

    let assistant = addon(&db, &agent, "assistant", &[PROPOSALS_WRITE]).await;
    let message = testing::inbox_message(&db, "visitor@elsewhere.test").await;
    let accepted = proposed(&agent, &assistant, message, brightfield).await;
    assert_eq!(origin(&agent, accepted).await, "mail");

    let names = json!({"names": {"en": "Hardware", "it": "Hardware"}});
    let topic = agent
        .does("POST", "/api/topics", names, StatusCode::CREATED)
        .await;
    let ada = Client::requester(&db, ADA).await;
    let body =
        json!({"title": "Scanner offline", "message": "Since noon.", "topic_id": topic["id"]});
    let in_the_portal = opened(&ada, "/api/portal/tickets", body).await;
    assert_eq!(origin(&agent, in_the_portal).await, "portal");

    let watchtower = addon(&db, &agent, "watchtower", &[TICKETS_WRITE]).await;
    for reference in [Value::Null, json!("disk-7")] {
        let body = json!({"customer_id": brightfield, "title": "Disk full",
                          "description": "Seen at 03:10.", "reference": reference});
        let by_addon = opened(&watchtower, "/api/addon/tickets", body).await;
        assert_eq!(origin(&agent, by_addon).await, "addon");
    }

    for requester in [Value::Null, json!(ADA)] {
        let body = json!({"customer_id": brightfield, "title": "Called about the VPN",
                          "requester_email": requester, "note": "Will call back."});
        let by_hand = opened(&agent, "/api/tickets", body).await;
        assert_eq!(origin(&agent, by_hand).await, "agent");
    }
}

/// A ticket that follows a closed one has the origin of the way it came, not that of the closed
/// ticket: by e-mail, in the portal, or opened by an agent from the inbox, by hand or by accepting
/// a proposal.
#[sqlx::test]
async fn a_ticket_that_follows_a_closed_one_has_an_origin_of_its_own(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let requester = testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;

    let by_mail = e_mail(&db, ADA, "Ada Fenwright", "Printer jams", None).await;
    let first: String = sqlx::query_scalar("SELECT rfc_message_id FROM messages")
        .fetch_one(&db)
        .await
        .unwrap();
    agent.moves(by_mail, "closed").await;
    let uri = |number: i64| format!("/api/portal/tickets/{number}/messages");
    let body = json!({"body": "It jams again."});
    let in_the_portal = opened(&ada, &uri(by_mail), body.clone()).await;
    let follows = async |number: i64| {
        agent.get(&format!("/api/tickets/{number}")).await["follows"]["number"].clone()
    };
    assert_eq!(follows(in_the_portal).await, by_mail);
    assert_eq!(origin(&agent, in_the_portal).await, "portal");
    assert_eq!(origin(&agent, by_mail).await, "mail", "the closed ticket");

    // Opened by hand, then written on by e-mail, which another e-mail answers once it is closed.
    let body = json!({"customer_id": brightfield, "title": "VPN down", "requester_email": ADA});
    let by_hand = opened(&agent, "/api/tickets", body).await;
    let joins = testing::inbox_message(&db, ADA).await;
    sqlx::query("UPDATE messages SET rfc_message_id = 'vpn@brightfield.test' WHERE id = $1")
        .bind(joins)
        .execute(&db)
        .await
        .unwrap();
    let attached = json!({"ticket_number": by_hand});
    agent
        .does(
            "POST",
            &format!("/api/inbox/{joins}/attach"),
            attached,
            StatusCode::NO_CONTENT,
        )
        .await;
    agent.moves(by_hand, "closed").await;
    let answers = Some("<vpn@brightfield.test>");
    let answered = e_mail(&db, ADA, "Ada Fenwright", "Re: VPN down", answers).await;
    assert_eq!(follows(answered).await, by_hand);
    assert_eq!(origin(&agent, answered).await, "mail");

    agent.moves(in_the_portal, "closed").await;
    crate::requesters::depart(&db, requester).await.unwrap();
    // From one who departed, so that it waits in the inbox.
    let headers = format!("From: {ADA}\r\nIn-Reply-To: <{first}>\r\nSubject: Re: Printer jams");
    let oakmont = testing::customer(&db, "Oakmont").await;
    let message = waiting(&db, &agent, &headers).await;
    let uri = format!("/api/inbox/{message}/ticket");
    let from_the_inbox = opened(&agent, &uri, json!({"customer_id": oakmont})).await;
    let assistant = addon(&db, &agent, "assistant", &[PROPOSALS_WRITE]).await;
    // Ada is a requester of Oakmont since: from someone the core does not know.
    let headers = headers.replace(ADA, "guest@elsewhere.test");
    let message = waiting(&db, &agent, &headers).await;
    let accepted = proposed(&agent, &assistant, message, brightfield).await;
    for number in [from_the_inbox, accepted] {
        assert_eq!(follows(number).await, by_mail);
        assert_eq!(origin(&agent, number).await, "mail");
    }
}

/// What happens to a ticket afterwards leaves its origin as it was: a message from the portal or
/// attached from the inbox, a state, a priority, another customer.
#[sqlx::test]
async fn nothing_changes_a_ticket_s_origin(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, brightfield, ADA).await;
    let ada = Client::requester(&db, ADA).await;

    let body = json!({"customer_id": brightfield, "title": "VPN down", "requester_email": ADA});
    let by_hand = opened(&agent, "/api/tickets", body).await;
    let uri = format!("/api/portal/tickets/{by_hand}/messages");
    let landed = opened(&ada, &uri, json!({"body": "Still down."})).await;
    assert_eq!(landed, by_hand);
    let message = testing::inbox_message(&db, ADA).await;
    let done = StatusCode::NO_CONTENT;
    let attach = format!("/api/inbox/{message}/attach");
    agent
        .does("POST", &attach, json!({"ticket_number": by_hand}), done)
        .await;
    agent.moves(by_hand, "waiting").await;
    let ticket = format!("/api/tickets/{by_hand}");
    let urgent = json!({"priority": "urgent"});
    agent
        .does("PUT", &format!("{ticket}/priority"), urgent, done)
        .await;
    let to = json!({"customer_id": oakmont, "requester": "remove"});
    agent
        .does("PUT", &format!("{ticket}/customer"), to, StatusCode::OK)
        .await;
    assert_eq!(origin(&agent, by_hand).await, "agent");
}

/// Who reads the origin: agents, one limited to some customers on the tickets they see. Add-ons and
/// requesters in the portal are given nothing of it.
#[sqlx::test]
async fn the_origin_is_for_agents_only(db: PgPool) {
    let agent = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, brightfield, ADA).await;
    let number = e_mail(&db, ADA, "Ada Fenwright", "Printer jams", None).await;

    let access = CustomerAccess::Only([brightfield].into());
    let limited = agent_with(&db, "lin@northgate.test", &[], &access).await;
    assert_eq!(origin(&limited, number).await, "mail");
    let body = json!({"customer_id": oakmont, "title": "Scanner offline"});
    let elsewhere = opened(&agent, "/api/tickets", body).await;
    let refused = limited
        .does(
            "GET",
            &format!("/api/tickets/{elsewhere}"),
            json!({}),
            StatusCode::NOT_FOUND,
        )
        .await;
    assert_eq!(refused.get("origin"), None);
    let list = limited.get("/api/tickets").await;
    assert_eq!(list.as_array().unwrap().len(), 1, "{list}");

    let reader = addon(&db, &agent, "reader", &[TICKETS_READ]).await;
    let read = reader.get(&format!("/api/addon/tickets/{number}")).await;
    assert_eq!(read["number"], number);
    assert_eq!(read.get("origin"), None, "{read}");

    let ada = Client::requester(&db, ADA).await;
    let list = ada.get("/api/portal/tickets").await;
    assert_eq!(list["tickets"][0]["number"], number);
    assert_eq!(list["tickets"][0].get("origin"), None, "{list}");
    let read = ada.get(&format!("/api/portal/tickets/{number}")).await;
    assert_eq!(read["number"], number);
    assert_eq!(read.get("origin"), None, "{read}");
}

/// The API description gives the origin as one of four values, always there, on the ticket as
/// agents read it and on its row of the list, and on nothing requesters read.
#[test]
fn the_specification_describes_the_origin() {
    let spec = serde_json::to_value(crate::http::openapi()).unwrap();
    let schemas = spec["components"]["schemas"].as_object().unwrap();
    assert_eq!(
        schemas["TicketOrigin"]["enum"],
        json!(["mail", "portal", "addon", "agent"])
    );
    // The ticket as agents read it: what add-ons read too, and what only agents are given.
    let for_agents = &schemas["AgentTicket"]["allOf"][1];
    for (name, schema) in [
        ("the ticket", for_agents),
        ("its row", &schemas["TicketSummary"]),
    ] {
        let required = schema["required"].as_array().unwrap();
        assert!(required.contains(&json!("origin")), "{name}: {schema}");
    }
    assert_eq!(schemas["TicketDetail"]["properties"].get("origin"), None);
    for (name, schema) in schemas
        .iter()
        .filter(|(name, _)| name.starts_with("Portal"))
    {
        assert_eq!(schema["properties"].get("origin"), None, "{name}");
    }
}

/// The upgrade from release 0.13.0 fills the origin of the tickets there are by what opened them:
/// an add-on, else a message written in the portal, else a received one, else an agent. A message
/// that joined the ticket later says nothing of how it was opened. It changes nothing else.
#[sqlx::test(migrations = false)]
async fn the_upgrade_fills_the_origin_of_the_tickets_there_are(db: PgPool) {
    let migrator = sqlx::migrate!();
    // The last migration of release 0.13.0.
    let mut migrations = migrator.iter();
    let released = migrations.find(|m| &*m.description == "ticket turns");
    migrator
        .run_to(released.unwrap().version, &db)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let ben = testing::requester(&db, brightfield, "ben@brightfield.test").await;
    let otto = testing::requester(&db, oakmont, "otto@oakmont.test").await;
    let agent = testing::agent(&db, "omar@northgate.test").await;

    let ticket =
        async |title: &str| ticket_there_was(&db, brightfield, Some(ada), title, "open", 20).await;
    // A message received at `hour`, by e-mail or written in the portal, that is on the ticket.
    let received = async |number: i64, subject: &str, in_portal: bool, hour: u8| {
        sqlx::query(
            "INSERT INTO messages (id, ticket_id, direction, from_address, subject,
                                   written_in_portal, created_at)
             SELECT gen_random_uuid(), id, 'inbound', $2, $3, $4, $5::timestamptz
             FROM tickets WHERE number = $1",
        )
        .bind(number)
        .bind(ADA)
        .bind(subject)
        .bind(in_portal)
        .bind(at(hour))
        .execute(&db)
        .await
        .unwrap();
    };
    let mut expected = Vec::new();

    let routed = ticket("Printer jams").await;
    received(routed, "Printer jams", false, 8).await;
    received(routed, "Printer jams", true, 9).await;
    expected.push((routed, "mail", "an e-mail, then a message in the portal"));
    let no_subject = ticket("(no subject)").await;
    received(no_subject, "", false, 8).await;
    expected.push((no_subject, "mail", "an e-mail without a subject"));
    let in_portal = ticket("Scanner offline").await;
    received(in_portal, "Scanner offline", true, 8).await;
    received(in_portal, "Re: Scanner offline", false, 9).await;
    expected.push((in_portal, "portal", "the portal, then an e-mail"));
    let sorted = ticket("Mouse broken").await;
    received(sorted, " Mouse broken ", false, 7).await;
    received(sorted, "Mouse broken", true, 9).await;
    expected.push((sorted, "mail", "a message in the inbox"));
    let sorted_no_subject = ticket("(no subject)").await;
    received(sorted_no_subject, " ", false, 7).await;
    expected.push((sorted_no_subject, "mail", "one without a subject"));
    let by_hand = ticket("Called about the VPN").await;
    expected.push((by_hand, "agent", "an agent"));
    let answered = ticket("Called about the fax").await;
    received(answered, "Called about the fax", false, 9).await;
    received(answered, "Called about the fax", true, 10).await;
    expected.push((answered, "agent", "an agent, then the requester wrote"));
    let attached = ticket("Called about the lift").await;
    received(attached, "The lift again", false, 7).await;
    expected.push((
        attached,
        "agent",
        "an agent, then an older message joined it",
    ));
    // What the database cannot tell from a ticket opened from that message.
    let same_title = ticket("Called about the badge").await;
    received(same_title, "Called about the badge", false, 7).await;
    expected.push((
        same_title,
        "mail",
        "an agent, then an older message of its title joined it",
    ));
    let replied = ticket("Called about the door").await;
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, subject, author_id,
                               to_address, created_at)
         SELECT gen_random_uuid(), id, 'outbound', $2, title, $3, $2, created_at
         FROM tickets WHERE number = $1",
    )
    .bind(replied)
    .bind(ADA)
    .bind(agent)
    .execute(&db)
    .await
    .unwrap();
    expected.push((replied, "agent", "an agent, who replied"));

    // Tickets that change no more, or whose people and customers left.
    let closed = ticket_there_was(&db, brightfield, Some(ada), "Old one", "closed", 20).await;
    received(closed, "Old one", false, 8).await;
    expected.push((closed, "mail", "an e-mail, closed since"));
    let departed = ticket_there_was(&db, brightfield, Some(ben), "Ben's", "waiting", 20).await;
    crate::requesters::depart(&db, ben).await.unwrap();
    expected.push((departed, "agent", "an agent, for one who departed"));
    let offboarded = ticket_there_was(&db, oakmont, Some(otto), "Otto's", "resolved", 20).await;
    crate::customers::offboard(&db, oakmont).await.unwrap();
    expected.push((offboarded, "agent", "an agent, for one offboarded"));

    // Opened by an add-on, then attached an older message with its very title.
    let watchtower = testing::addon(&db, "watchtower").await;
    let by_addon = ticket_there_was(&db, brightfield, None, "Disk full", "open", 20).await;
    sqlx::query("UPDATE tickets SET opened_by_addon_id = $2 WHERE number = $1")
        .bind(by_addon)
        .bind(watchtower.id)
        .execute(&db)
        .await
        .unwrap();
    received(by_addon, "Disk full", false, 7).await;
    expected.push((by_addon, "addon", "an add-on"));

    migrator.run(&db).await.unwrap();
    let agent = Client::new(&db).await;
    for (number, from, what) in expected {
        assert_eq!(origin(&agent, number).await, from, "opened by {what}");
        let ticket = agent.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(ticket["updated_at"], at(20), "opened by {what}");
    }
}
