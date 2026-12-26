//! A requester writes messages in the portal on the tickets they see (docs/domain-rules.md,
//! "Portal"; ADR 0017): their own and, for a key requester, every ticket of their customer. A
//! message written in the portal counts as one received by e-mail: it reopens a resolved ticket,
//! and on a closed one opens a new ticket for the writer. It changes no address replies go to,
//! except the first message of a ticket opened in the portal. A ticket the requester does not see
//! answers as one that does not exist.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_open_ticket::deliver;
use super::portal_sessions::signed_out;
use super::{Client, agent_with};
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// The address Ada signs in with: her second, so that a reply going there is no default.
const SIGNED_IN_WITH: &str = "ada.fenwright@brightfield.test";
/// The address Ada writes from by e-mail: her first.
const ADA_S_MAIL: &str = "ada@brightfield.test";

/// Northgate, the help desk's own organization, with Sara; Brightfield with Ada, signed in to the
/// portal with her second address, Kim, its key requester, and Lea; Oakmont with Otto. Ada, Lea
/// and Otto each opened a ticket by e-mail; Brightfield has one without a requester; Sara's
/// "Mail is down" is a parent, of Ada's child.
struct Desk {
    agent: Client,
    ada: Client,
    kim: Client,
    lea: Client,
    sara: Client,
    ada_id: Uuid,
    kim_id: Uuid,
    lea_id: Uuid,
    brightfield: Uuid,
    ada_s: i64,
    lea_s: i64,
    otto_s: i64,
    nobody_s: i64,
    parent: i64,
    child: i64,
}

/// What the agents' API answers `agent` doing `method` on `uri` with `body`, which must be
/// `expected`.
async fn agent_does(agent: &Client, method: &str, uri: &str, body: Value, expected: StatusCode) {
    let (status, answer) = agent.call(method, uri, Some(body)).await;
    assert_eq!(status, expected, "{method} {uri}: {answer}");
}

/// Routes an e-mail from `from`, named `name`, with `subject`, answering `in_reply_to` when given;
/// the number of the ticket it landed on.
pub(super) async fn e_mail(
    db: &PgPool,
    from: &str,
    name: &str,
    subject: &str,
    in_reply_to: Option<&str>,
) -> i64 {
    e_mail_by(&Clock::system(), db, from, name, subject, in_reply_to).await
}

/// As [`e_mail`], read by the core at the time of `clock`.
pub(super) async fn e_mail_by(
    clock: &Clock,
    db: &PgPool,
    from: &str,
    name: &str,
    subject: &str,
    in_reply_to: Option<&str>,
) -> i64 {
    let reply = in_reply_to.map_or(String::new(), |id| format!("In-Reply-To: {id}\r\n"));
    let raw = format!(
        "From: {name} <{from}>\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <{}@mail.test>\r\n\
         {reply}Subject: {subject}\r\n\r\nWritten by e-mail.\r\n",
        Uuid::new_v4()
    );
    let mut tx = db.begin().await.unwrap();
    let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let routed = crate::mail::route(&mut tx, clock, &incoming).await.unwrap();
    tx.commit().await.unwrap();
    let ticket = match routed {
        crate::mail::Routed::NewTicket { ticket_id } | crate::mail::Routed::Reply { ticket_id } => {
            ticket_id
        }
        other => panic!("the e-mail landed on no ticket: {other:?}"),
    };
    sqlx::query_scalar("SELECT number FROM tickets WHERE id = $1")
        .bind(ticket)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn desk(db: &PgPool) -> Desk {
    let northgate = testing::help_desk(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    testing::requester(db, northgate, "sara@northgate.test").await;
    let ada = testing::requester(db, brightfield, ADA_S_MAIL).await;
    crate::requesters::add_address(db, ada, SIGNED_IN_WITH, &CustomerAccess::All)
        .await
        .unwrap();
    let kim = testing::requester(db, brightfield, "kim@brightfield.test").await;
    crate::key_requesters::mark(db, kim, None).await.unwrap();
    let lea = testing::requester(db, brightfield, "lea@brightfield.test").await;
    testing::requester(db, oakmont, "otto@oakmont.test").await;

    let ada_s = e_mail(db, ADA_S_MAIL, "Ada Fenwright", "Printer jams", None).await;
    let lea_s = e_mail(
        db,
        "lea@brightfield.test",
        "Lea Brook",
        "Monitor flickers",
        None,
    )
    .await;
    let otto_s = e_mail(
        db,
        "otto@oakmont.test",
        "Otto Vale",
        "Scanner offline",
        None,
    )
    .await;
    let nobody_s = testing::ticket(db, brightfield, None, "<disk@monitoring.test>").await;
    let parent = e_mail(db, "sara@northgate.test", "Sara", "Mail is down", None).await;
    let child = e_mail(db, ADA_S_MAIL, "Ada Fenwright", "No mail", None).await;
    let agent = Client::new(db).await;
    agent_does(
        &agent,
        "PUT",
        &format!("/api/tickets/{child}/parent"),
        json!({"parent_number": parent}),
        StatusCode::NO_CONTENT,
    )
    .await;

    Desk {
        ada: Client::requester(db, SIGNED_IN_WITH).await,
        kim: Client::requester(db, "kim@brightfield.test").await,
        lea: Client::requester(db, "lea@brightfield.test").await,
        sara: Client::requester(db, "sara@northgate.test").await,
        agent,
        ada_id: ada,
        kim_id: kim,
        lea_id: lea,
        brightfield,
        ada_s,
        lea_s,
        otto_s,
        nobody_s,
        parent,
        child,
    }
}

/// What the portal answers `client` writing `body` on ticket `number`.
async fn write(client: &Client, number: i64, body: &str) -> (StatusCode, Value) {
    client
        .call(
            "POST",
            &format!("/api/portal/tickets/{number}/messages"),
            Some(json!({"body": body})),
        )
        .await
}

/// Writes `body` on ticket `number` as `client`, which must succeed; the number of the ticket the
/// message is on.
async fn written(client: &Client, number: i64, body: &str) -> i64 {
    let (status, answer) = write(client, number, body).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    answer["number"].as_i64().unwrap()
}

/// The ticket numbered `number` as agents see it.
async fn ticket(desk: &Desk, number: i64) -> Value {
    desk.agent.get(&format!("/api/tickets/{number}")).await
}

/// The messages of ticket `number`'s timeline, as agents see them.
async fn messages(desk: &Desk, number: i64) -> Vec<Value> {
    ticket(desk, number).await["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "message")
        .cloned()
        .collect()
}

/// A message written in the portal is stored as one received on the ticket, marked as written in
/// the portal, from the address the requester signed in with and under their name: agents see who
/// wrote it, and the requester reads it as theirs. The ticket stays theirs.
#[sqlx::test]
async fn a_requester_writes_on_their_own_ticket(db: PgPool) {
    let desk = desk(&db).await;
    sqlx::query("UPDATE requesters SET name = 'Ada Fenwright' WHERE id = $1")
        .bind(desk.ada_id)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        written(&desk.ada, desk.ada_s, "  It jams on every page now.  ").await,
        desk.ada_s
    );

    let ticket = ticket(&desk, desk.ada_s).await;
    assert_eq!(ticket["requester"]["id"], desk.ada_id.to_string());
    let messages = messages(&desk, desk.ada_s).await;
    assert_eq!(messages.len(), 2, "{messages:?}");
    let message = &messages[1];
    assert_eq!(message["direction"], "inbound");
    assert_eq!(message["written_in_portal"], true);
    assert_eq!(message["from_address"], SIGNED_IN_WITH);
    assert_eq!(message["from_name"], "Ada Fenwright");
    assert_eq!(message["subject"], "Printer jams");
    assert_eq!(message["body_text"], "It jams on every page now.");
    assert_eq!(messages[0]["written_in_portal"], false);

    let read = desk
        .ada
        .get(&format!("/api/portal/tickets/{}", desk.ada_s))
        .await;
    let conversation = read["conversation"].as_array().unwrap();
    assert_eq!(conversation.len(), 2, "{read}");
    assert_eq!(conversation[1]["yours"], true);
    assert_eq!(conversation[1]["body"], "It jams on every page now.");
}

/// A message written in the portal reopens a waiting or a resolved ticket, as one received by
/// e-mail does, and add-ons hear the message changed its state; an open ticket stays open. Each
/// counts as a change of the ticket.
#[sqlx::test]
async fn a_message_reopens_a_waiting_or_resolved_ticket(db: PgPool) {
    let desk = desk(&db).await;
    for state in ["waiting", "resolved", "open"] {
        agent_does(
            &desk.agent,
            "PUT",
            &format!("/api/tickets/{}/state", desk.ada_s),
            super::state_change(state),
            StatusCode::NO_CONTENT,
        )
        .await;
        let before = ticket(&desk, desk.ada_s).await["updated_at"].clone();
        written(&desk.ada, desk.ada_s, "Any news?").await;
        let after = ticket(&desk, desk.ada_s).await;
        assert_eq!(after["state"], "open", "from {state}");
        assert_ne!(after["updated_at"], before, "from {state}");
    }
    let changes = testing::state_changes(&db).await;
    let by_messages: Vec<(&Value, &Value)> = changes
        .iter()
        .filter(|change| change["changed_by"]["kind"] == "message")
        .map(|change| (&change["old_state"], &change["new_state"]))
        .collect();
    assert_eq!(
        by_messages,
        [
            (&json!("waiting"), &json!("open")),
            (&json!("resolved"), &json!("open"))
        ]
    );
}

/// On a closed ticket, the message opens a new ticket of the writer's own, of their customer,
/// with the closed ticket's title and the message as its first, and the answer gives its number;
/// agents see that it follows the closed ticket, which stays as it was but for listing it among
/// the tickets that follow it, and the portal shows nothing of it. So for a key requester writing
/// on a colleague's closed ticket: the new ticket is theirs, and follows the colleague's.
#[sqlx::test]
async fn on_a_closed_ticket_a_message_opens_a_new_ticket_for_the_writer(db: PgPool) {
    let desk = desk(&db).await;
    for (writer, writer_id, closed) in [
        (&desk.ada, desk.ada_id, desk.ada_s),
        (&desk.kim, desk.kim_id, desk.lea_s),
    ] {
        agent_does(
            &desk.agent,
            "PUT",
            &format!("/api/tickets/{closed}/state"),
            json!({"state": "closed"}),
            StatusCode::NO_CONTENT,
        )
        .await;
        let was = ticket(&desk, closed).await;
        let new = written(writer, closed, "It happens again.").await;
        assert_ne!(new, closed);
        // All the same but its requester's count of tickets, when the new one is theirs too, and
        // the new one following it.
        let mut is = ticket(&desk, closed).await;
        is["requester"]["ticket_count"] = was["requester"]["ticket_count"].clone();
        assert_eq!(
            is["followed_by"],
            json!([{"number": new, "title": was["title"]}])
        );
        is["followed_by"] = was["followed_by"].clone();
        assert_eq!(is, was, "the closed ticket changed");

        let opened = ticket(&desk, new).await;
        assert_eq!(opened["state"], "open");
        assert_eq!(opened["title"], was["title"]);
        assert_eq!(
            opened["follows"],
            json!({"number": closed, "title": was["title"]}),
            "the new ticket follows the closed one"
        );
        assert_eq!(opened["customer"]["id"], desk.brightfield.to_string());
        assert_eq!(opened["requester"]["id"], writer_id.to_string());
        assert_eq!(opened["topic"], Value::Null);
        let messages = messages(&desk, new).await;
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert_eq!(messages[0]["body_text"], "It happens again.");
        assert_eq!(messages[0]["written_in_portal"], true);
        // The writer reads it among their tickets.
        let read = writer.get(&format!("/api/portal/tickets/{new}")).await;
        assert_eq!(read["conversation"][0]["yours"], true, "{read}");
        // Which ticket it follows is for agents: the portal shows nothing of it.
        assert_eq!(read.get("follows"), None, "{read}");
    }
}

/// The closed ticket a portal message's new ticket follows is read as the agent's customer access
/// lets them read it now: once Lea moves to Oakmont, taking her closed ticket along, an agent with
/// access to Brightfield only reads its number on Kim's new ticket, without its title.
#[sqlx::test]
async fn a_followed_ticket_moved_out_of_the_access_shows_its_number_only(db: PgPool) {
    let desk = desk(&db).await;
    let closed = desk.lea_s;
    agent_does(
        &desk.agent,
        "PUT",
        &format!("/api/tickets/{closed}/state"),
        json!({"state": "closed"}),
        StatusCode::NO_CONTENT,
    )
    .await;
    let new = written(&desk.kim, closed, "Lea's monitor flickers again.").await;
    let oakmont = ticket(&desk, desk.otto_s).await["customer"]["id"].clone();
    let lea_s_other = e_mail(&db, "lea@brightfield.test", "Lea Brook", "Keyboard", None).await;
    agent_does(
        &desk.agent,
        "PUT",
        &format!("/api/tickets/{lea_s_other}/customer"),
        json!({"customer_id": oakmont, "requester": "move"}),
        StatusCode::OK,
    )
    .await;
    assert_eq!(ticket(&desk, closed).await["customer"]["id"], oakmont);

    assert_eq!(
        ticket(&desk, new).await["follows"],
        json!({"number": closed, "title": "Monitor flickers"})
    );
    let brightfield_only = agent_with(
        &db,
        "nina@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![desk.brightfield]),
    )
    .await;
    let seen = brightfield_only.get(&format!("/api/tickets/{new}")).await;
    assert_eq!(seen["follows"], json!({"number": closed, "title": null}));
}

/// A key requester writes on every ticket of their customer they see, a colleague's and one
/// without a requester, which keep their requester, or none; the colleague's replies still go to
/// the colleague.
#[sqlx::test]
async fn a_key_requester_writes_on_their_customer_s_tickets(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        written(&desk.kim, desk.lea_s, "Lea's monitor is ours.").await,
        desk.lea_s
    );
    assert_eq!(
        written(&desk.kim, desk.nobody_s, "We cleaned up.").await,
        desk.nobody_s
    );
    assert_eq!(
        ticket(&desk, desk.lea_s).await["requester"]["id"],
        desk.lea_id.to_string()
    );
    assert_eq!(ticket(&desk, desk.nobody_s).await["requester"], Value::Null);
    for number in [desk.lea_s, desk.nobody_s] {
        let messages = messages(&desk, number).await;
        assert_eq!(
            messages.last().unwrap()["from_address"],
            "kim@brightfield.test"
        );
    }

    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{}/replies", desk.lea_s),
        json!({"body": "Replaced."}),
        StatusCode::ACCEPTED,
    )
    .await;
    let sent = deliver(&db, &desk.agent).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "lea@brightfield.test");
}

/// A requester who is no key requester writes only on their own tickets, their child included: a
/// colleague's, one without a requester, another customer's, a parent, even to its own requester,
/// and a ticket that does not exist answer alike, as a ticket that does not exist, and nothing is
/// written.
#[sqlx::test]
async fn every_ticket_the_requester_does_not_see_answers_as_one_that_does_not_exist(db: PgPool) {
    let desk = desk(&db).await;
    let not_found = (StatusCode::NOT_FOUND, json!({"error": "Ticket not found."}));
    for (who, client, number) in [
        ("a colleague's", &desk.ada, desk.lea_s),
        ("one without a requester", &desk.lea, desk.nobody_s),
        ("another customer's", &desk.kim, desk.otto_s),
        ("a parent, to a key requester", &desk.kim, desk.parent),
        ("a parent, to its requester", &desk.sara, desk.parent),
        ("missing", &desk.ada, 999_999),
    ] {
        let before = if number == 999_999 {
            Vec::new()
        } else {
            messages(&desk, number).await
        };
        assert_eq!(
            write(client, number, "Let me in.").await,
            not_found,
            "{who}"
        );
        if number != 999_999 {
            assert_eq!(messages(&desk, number).await, before, "{who}");
        }
    }
    assert_eq!(
        written(&desk.ada, desk.child, "Still no mail.").await,
        desk.child
    );
}

/// A message needs some text: one of spaces only is refused, and nothing is written.
#[sqlx::test]
async fn a_message_needs_some_text(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        write(&desk.ada, desk.ada_s, " \n ").await,
        (
            StatusCode::CONFLICT,
            json!({"error": "A message needs some text."})
        )
    );
    assert_eq!(messages(&desk, desk.ada_s).await.len(), 1);
}

/// A requester who departed, or whose customer was offboarded, is signed out and writes nothing.
#[sqlx::test]
async fn a_departed_requester_or_one_of_an_offboarded_customer_writes_nothing(db: PgPool) {
    let desk = desk(&db).await;
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/requesters/{}/depart", desk.ada_id),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(write(&desk.ada, desk.ada_s, "Hello?").await, signed_out());
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/customers/{}/offboard", desk.brightfield),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(write(&desk.kim, desk.lea_s, "Hello?").await, signed_out());
    assert_eq!(messages(&desk, desk.ada_s).await.len(), 1);
    assert_eq!(messages(&desk, desk.lea_s).await.len(), 1);
}

/// Replies the agent sends on ticket `number`, without picking an address; where each went.
async fn reply(db: &PgPool, desk: &Desk, number: i64) -> Vec<String> {
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        json!({"body": "Done."}),
        StatusCode::ACCEPTED,
    )
    .await;
    deliver(db, &desk.agent)
        .await
        .into_iter()
        .map(|(to, _)| to)
        .collect()
}

/// On a ticket that began by e-mail, a message written in the portal, signed in with another
/// address, changes no address replies go to: they keep going where the requester last wrote
/// from by e-mail.
#[sqlx::test]
async fn on_a_ticket_born_by_e_mail_a_portal_message_changes_no_reply_address(db: PgPool) {
    let desk = desk(&db).await;
    written(&desk.ada, desk.ada_s, "It jams on every page now.").await;
    assert_eq!(reply(&db, &desk, desk.ada_s).await, [ADA_S_MAIL]);
}

/// On a ticket opened by hand, a message written in the portal before any reply is no address
/// replies go to either: the agent still picks one among the requester's, and later replies go
/// there.
#[sqlx::test]
async fn on_a_ticket_opened_by_hand_a_portal_message_changes_no_reply_address(db: PgPool) {
    let desk = desk(&db).await;
    let (status, answer) = desk
        .agent
        .call(
            "POST",
            "/api/tickets",
            Some(json!({
                "customer_id": desk.brightfield,
                "title": "Called about the VPN",
                "requester_email": ADA_S_MAIL,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let number = answer["number"].as_i64().unwrap();
    written(&desk.ada, number, "As I said on the phone.").await;

    let (status, answer) = desk
        .agent
        .call(
            "POST",
            &format!("/api/tickets/{number}/replies"),
            Some(json!({"body": "Which address?"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        json!({"body": "Fixed.", "to": ADA_S_MAIL}),
        StatusCode::ACCEPTED,
    )
    .await;
    deliver(&db, &desk.agent).await;
    written(&desk.ada, number, "Thank you.").await;
    assert_eq!(reply(&db, &desk, number).await, [ADA_S_MAIL]);
}

/// On a ticket opened in the portal, replies go to the address the requester signed in with to
/// open it, and messages written there later change nothing; once they write on it by e-mail,
/// replies go where they wrote from, and a later message written in the portal changes nothing
/// either.
#[sqlx::test]
async fn on_a_ticket_opened_in_the_portal_replies_follow_the_e_mail_written_on_it(db: PgPool) {
    let desk = desk(&db).await;
    // A ticket opened by writing on a closed one is opened in the portal too.
    agent_does(
        &desk.agent,
        "PUT",
        &format!("/api/tickets/{}/state", desk.ada_s),
        json!({"state": "closed"}),
        StatusCode::NO_CONTENT,
    )
    .await;
    let number = written(&desk.ada, desk.ada_s, "It jams again.").await;
    // Signed in again with her first address, she writes on it.
    let ada_by_first = Client::requester(&db, ADA_S_MAIL).await;
    written(&ada_by_first, number, "Also on the second tray.").await;
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        json!({"body": "Which model?"}),
        StatusCode::ACCEPTED,
    )
    .await;
    let sent = deliver(&db, &desk.agent).await;
    assert_eq!(
        sent.iter().map(|(to, _)| to.as_str()).collect::<Vec<_>>(),
        [SIGNED_IN_WITH]
    );

    // She answers by e-mail from her first address, then writes in the portal again.
    e_mail(
        &db,
        ADA_S_MAIL,
        "Ada Fenwright",
        "Re: Printer jams",
        Some(&sent[0].1),
    )
    .await;
    written(&desk.ada, number, "And now it smokes.").await;
    assert_eq!(reply(&db, &desk, number).await, [ADA_S_MAIL]);
}
