//! The tickets a requester sees in the portal, and their conversation (docs/domain-rules.md,
//! "Portal"; ADR 0017): those they are the requester of, and for a key requester every ticket of
//! their customer; never a parent ticket, not even to the help desk's own organization's
//! requesters; a child of their customer they see is theirs to see. Any other ticket answers as
//! one that does not exist.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon};
use crate::testing;

/// A number no ticket has.
const MISSING: i64 = 999_999;

/// Northgate, the help desk's own organization, with Sara; Brightfield with Ada and Kim, Kim its
/// key requester; Oakmont with Otto. Sara's "Mail is down" is a parent, of Ada's child; her
/// "Backup failed" sent an announcement to the customers of the hosted mail service, Brightfield,
/// and is a parent too, without children; her "New laptop" is a ticket of her own. Ada has a
/// ticket open and one closed besides her child; Kim, Otto and nobody (Brightfield's, opened
/// without a requester) have one each. Each ticket was last changed in the order listed here.
struct Desk {
    agent: Client,
    ada: Client,
    kim: Client,
    sara: Client,
    ada_id: Uuid,
    kim_id: Uuid,
    sara_id: Uuid,
    northgate: Uuid,
    brightfield: Uuid,
    oakmont: Uuid,
    ada_open: i64,
    ada_closed: i64,
    ada_child: i64,
    kim_ticket: i64,
    otto_ticket: i64,
    nobody_s_ticket: i64,
    parent: i64,
    announcing: i64,
    sara_s_own: i64,
}

/// A ticket of `customer` titled `title`, with one message received, of `requester` if any.
async fn ticket(db: &PgPool, customer: Uuid, requester: Option<Uuid>, title: &str) -> i64 {
    let number = testing::ticket(db, customer, requester, &format!("<{}>", Uuid::new_v4())).await;
    sqlx::query("UPDATE tickets SET title = $2, updated_at = clock_timestamp() WHERE number = $1")
        .bind(number)
        .bind(title)
        .execute(db)
        .await
        .unwrap();
    number
}

async fn desk(db: &PgPool) -> Desk {
    let northgate = testing::help_desk(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let sara = testing::requester(db, northgate, "sara@northgate.test").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let kim = testing::requester(db, brightfield, "kim@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    crate::key_requesters::mark(db, kim, None).await.unwrap();
    let mail = crate::catalog::create_service(db, "Hosted mail", "")
        .await
        .unwrap();
    crate::catalog::use_service(db, mail, brightfield)
        .await
        .unwrap();

    let parent = ticket(db, northgate, Some(sara), "Mail is down").await;
    let announcing = ticket(db, northgate, Some(sara), "Backup failed").await;
    let sara_s_own = ticket(db, northgate, Some(sara), "New laptop").await;
    let kim_ticket = ticket(db, brightfield, Some(kim), "Monitor flickers").await;
    let otto_ticket = ticket(db, oakmont, Some(otto), "Scanner offline").await;
    let nobody_s_ticket = ticket(db, brightfield, None, "Disk almost full").await;
    let ada_closed = ticket(db, brightfield, Some(ada), "Old badge").await;
    let ada_open = ticket(db, brightfield, Some(ada), "Printer jams").await;
    let ada_child = ticket(db, brightfield, Some(ada), "No mail since this morning").await;

    let agent = Client::new(db).await;
    for (method, uri, body, expected) in [
        (
            "PUT",
            format!("/api/tickets/{ada_child}/parent"),
            json!({"parent_number": parent}),
            StatusCode::NO_CONTENT,
        ),
        (
            "PUT",
            format!("/api/tickets/{ada_closed}/state"),
            json!({"state": "closed"}),
            StatusCode::NO_CONTENT,
        ),
        (
            "PUT",
            format!("/api/tickets/{announcing}/services/{mail}"),
            json!({}),
            StatusCode::NO_CONTENT,
        ),
        (
            "POST",
            format!("/api/tickets/{announcing}/announcements"),
            json!({"body": "The backup is running again."}),
            StatusCode::CREATED,
        ),
    ] {
        let (status, answer) = agent.call(method, &uri, Some(body)).await;
        assert_eq!(status, expected, "{method} {uri}: {answer}");
    }
    // The order of their last change: Ada's open ticket, then her child, last.
    for number in [ada_closed, ada_open, ada_child] {
        sqlx::query("UPDATE tickets SET updated_at = clock_timestamp() WHERE number = $1")
            .bind(number)
            .execute(db)
            .await
            .unwrap();
    }

    Desk {
        ada: Client::requester(db, "ada@brightfield.test").await,
        kim: Client::requester(db, "kim@brightfield.test").await,
        sara: Client::requester(db, "sara@northgate.test").await,
        ada_id: ada,
        kim_id: kim,
        sara_id: sara,
        northgate,
        brightfield,
        oakmont,
        agent,
        ada_open,
        ada_closed,
        ada_child,
        kim_ticket,
        otto_ticket,
        nobody_s_ticket,
        parent,
        announcing,
        sara_s_own,
    }
}

/// The numbers of the tickets `client` lists at `uri`, in the list's order.
async fn listed(client: &Client, uri: &str) -> Vec<i64> {
    client.get(uri).await["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| ticket["number"].as_i64().unwrap())
        .collect()
}

/// A requester lists the tickets they are the requester of, the last changed first, their child
/// among them; none of their colleagues', nor of another customer, nor their customer's without a
/// requester.
#[sqlx::test]
async fn a_requester_lists_the_tickets_they_are_the_requester_of(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        listed(&desk.ada, "/api/portal/tickets").await,
        [desk.ada_child, desk.ada_open, desk.ada_closed]
    );
}

/// What the portal answers for `number` to `client`.
async fn read(client: &Client, number: i64) -> (StatusCode, Value) {
    client
        .call("GET", &format!("/api/portal/tickets/{number}"), None)
        .await
}

/// A requester reads their own tickets, their child included; a colleague's, another customer's,
/// their customer's without a requester and a parent answer exactly as a ticket that does not
/// exist.
#[sqlx::test]
async fn every_other_ticket_answers_as_one_that_does_not_exist(db: PgPool) {
    let desk = desk(&db).await;
    let missing = read(&desk.ada, MISSING).await;
    assert_eq!(
        missing,
        (StatusCode::NOT_FOUND, json!({"error": "Ticket not found."}))
    );
    for number in [desk.ada_open, desk.ada_closed, desk.ada_child] {
        let (status, ticket) = read(&desk.ada, number).await;
        assert_eq!(status, StatusCode::OK, "{number}: {ticket}");
        assert_eq!(ticket["number"], number);
    }
    for (whose, number) in [
        ("a colleague's", desk.kim_ticket),
        ("another customer's", desk.otto_ticket),
        ("her customer's without a requester", desk.nobody_s_ticket),
        ("her child's parent", desk.parent),
        ("a parent that announced to her customer", desk.announcing),
    ] {
        assert_eq!(read(&desk.ada, number).await, missing, "{whose}");
    }
}

/// A parent ticket is never shown, not even to its requester of the help desk's own organization,
/// whether it has children or only sent announcements; their other tickets are.
#[sqlx::test]
async fn a_parent_ticket_is_never_shown_not_even_to_its_requester(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        listed(&desk.sara, "/api/portal/tickets").await,
        [desk.sara_s_own]
    );
    let missing = read(&desk.sara, MISSING).await;
    for parent in [desk.parent, desk.announcing] {
        assert_eq!(read(&desk.sara, parent).await, missing, "{parent}");
    }
    assert_eq!(read(&desk.sara, desk.sara_s_own).await.0, StatusCode::OK);

    // A ticket stops being shown once it becomes a parent.
    let (status, answer) = desk
        .agent
        .call(
            "PUT",
            &format!("/api/tickets/{}/parent", desk.kim_ticket),
            Some(json!({"parent_number": desk.sara_s_own})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    assert_eq!(
        listed(&desk.sara, "/api/portal/tickets").await,
        Vec::<i64>::new()
    );
    assert_eq!(read(&desk.sara, desk.sara_s_own).await, missing);
}

/// The list gives each ticket's number, title, state, what it waits for, whose it is, topic and
/// last change, and nothing else; a requester who is not a key requester's list names no customer,
/// and every ticket in it is their own.
#[sqlx::test]
async fn the_list_gives_number_title_state_whose_topic_and_last_change(db: PgPool) {
    let desk = desk(&db).await;
    let list = desk.ada.get("/api/portal/tickets?state=closed").await;
    let updated_at = list["tickets"][0]["updated_at"].clone();
    assert!(updated_at.is_string(), "{list}");
    assert_eq!(
        list,
        json!({
            "customer": null,
            "tickets": [{
                "number": desk.ada_closed,
                "title": "Old badge",
                "state": "closed",
                "waiting_reason": null,
                "agreed_date": null,
                "requester": {"kind": "you"},
                "topic": null,
                "updated_at": updated_at,
            }],
        })
    );
}

/// The list is filtered by state, one or several; a state tickets do not have is refused.
#[sqlx::test]
async fn the_list_is_filtered_by_state(db: PgPool) {
    let desk = desk(&db).await;
    let (status, answer) = desk
        .agent
        .call(
            "PUT",
            &format!("/api/tickets/{}/state", desk.ada_child),
            Some(super::state_change("waiting")),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
    for (filter, expected) in [
        ("open", vec![desk.ada_open]),
        ("waiting,closed", vec![desk.ada_child, desk.ada_closed]),
        ("resolved", vec![]),
        ("", vec![desk.ada_child, desk.ada_open, desk.ada_closed]),
    ] {
        assert_eq!(
            listed(&desk.ada, &format!("/api/portal/tickets?state={filter}")).await,
            expected,
            "{filter}"
        );
    }
    assert_eq!(
        desk.ada
            .call("GET", "/api/portal/tickets?state=pending", None)
            .await,
        (
            StatusCode::BAD_REQUEST,
            json!({"error": "Unknown ticket state \"pending\"."})
        )
    );
}

/// The path of Account › Unlock, which [`unlock_ada_s_account`] gives Ada's open ticket.
fn account_unlock() -> Value {
    json!({"en": "Account › Unlock", "it": "Account › Sblocco"})
}

/// Adds Account › Unlock to the list of topics and gives it to Ada's open ticket.
async fn unlock_ada_s_account(desk: &Desk) {
    let mut topics: Vec<String> = Vec::new();
    for (en, it) in [("Account", "Account"), ("Unlock", "Sblocco")] {
        let (status, added) = desk
            .agent
            .call(
                "POST",
                "/api/topics",
                Some(json!({"parent_id": topics.last(), "names": {"en": en, "it": it}})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{added}");
        topics.push(added["id"].as_str().unwrap().to_owned());
    }
    let (status, answer) = desk
        .agent
        .call(
            "PUT",
            &format!("/api/tickets/{}/topic", desk.ada_open),
            Some(json!({"topic_id": topics[1]})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
}

/// A ticket's topic shows with its path in each language, also when it is hidden from requesters:
/// the requester's ticket never looks unclassified.
#[sqlx::test]
async fn the_topic_shows_with_its_path_even_when_hidden_from_requesters(db: PgPool) {
    let desk = desk(&db).await;
    unlock_ada_s_account(&desk).await;
    // Hidden from requesters, as the list of topics will let agents say.
    sqlx::query("UPDATE topics SET seen_by_requesters = false")
        .execute(&db)
        .await
        .unwrap();

    let list = desk.ada.get("/api/portal/tickets?state=open").await;
    assert_eq!(list["tickets"][0]["topic"], account_unlock(), "{list}");
    assert_eq!(
        read(&desk.ada, desk.ada_open).await.1["topic"],
        account_unlock()
    );
    assert_eq!(
        read(&desk.ada, desk.ada_child).await.1["topic"],
        json!(null)
    );
}

/// A ticket keeps a retired topic, and the requester still sees it, by the same path.
#[sqlx::test]
async fn a_retired_topic_still_shows(db: PgPool) {
    let desk = desk(&db).await;
    unlock_ada_s_account(&desk).await;
    // Retired with the topic above it, as the list of topics will let agents do.
    sqlx::query("UPDATE topics SET retired_at = now()")
        .execute(&db)
        .await
        .unwrap();

    let list = desk.ada.get("/api/portal/tickets?state=open").await;
    assert_eq!(list["tickets"][0]["topic"], account_unlock(), "{list}");
    assert_eq!(
        read(&desk.ada, desk.ada_open).await.1["topic"],
        account_unlock()
    );
}

/// A message received on ticket `number` from `address`, which its e-mail names `name`.
async fn received(db: &PgPool, number: i64, address: &str, name: &str, body: &str) {
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, from_name, subject, body_text)
         SELECT $1, id, 'inbound', $3, $4, title, $5 FROM tickets WHERE number = $2",
    )
    .bind(Uuid::new_v4())
    .bind(number)
    .bind(address)
    .bind(name)
    .bind(body)
    .execute(db)
    .await
    .unwrap();
}

/// The outbox sends every message waiting in it.
async fn outbox_sends_everything(db: &PgPool) {
    sqlx::query("UPDATE messages SET sent_at = now() WHERE direction = 'outbound'")
        .execute(db)
        .await
        .unwrap();
}

/// The conversation is the messages the help desk received on the ticket, by whom the e-mail
/// named, and the replies it sent, under its own name, oldest first: never a note, a draft, a
/// proposal, a reply still waiting in the outbox, nor where a reply went.
#[sqlx::test]
async fn the_conversation_is_the_messages_received_and_the_replies_sent(db: PgPool) {
    let desk = desk(&db).await;
    let number = desk.ada_open;
    received(
        &db,
        number,
        "ada@brightfield.test",
        "Ada Fenwright",
        "It jams on every page.",
    )
    .await;
    let agent = &desk.agent;
    let on = |what: &str| format!("/api/tickets/{number}/{what}");
    for (method, uri, body, expected) in [
        (
            "POST",
            on("replies"),
            json!({"body": "Please open tray 2."}),
            StatusCode::ACCEPTED,
        ),
        (
            "POST",
            on("notes"),
            json!({"body": "Tray 2 has a worn roller."}),
            StatusCode::CREATED,
        ),
    ] {
        let (status, answer) = agent.call(method, &uri, Some(body)).await;
        assert_eq!(status, expected, "{method} {uri}: {answer}");
    }
    outbox_sends_everything(&db).await;
    received(&db, number, "kim@brightfield.test", "", "Same here.").await;
    for (method, uri, body, expected) in [
        (
            "POST",
            on("replies"),
            json!({"body": "A technician is on the way."}),
            StatusCode::ACCEPTED,
        ),
        (
            "PUT",
            on("draft"),
            json!({"mode": "reply", "body": "The roller is replaced"}),
            StatusCode::NO_CONTENT,
        ),
    ] {
        let (status, answer) = agent.call(method, &uri, Some(body)).await;
        assert_eq!(status, expected, "{method} {uri}: {answer}");
    }
    let assistant = addon(&db, agent, "assistant", &["proposals:write"]).await;
    let (status, answer) = assistant
        .call(
            "POST",
            "/api/addon/proposals",
            Some(
                json!({"ticket_number": number, "rationale": "It stops the work.",
                "content": {"kind": "priority", "priority": "high"}}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let (status, ticket) = read(&desk.ada, number).await;
    assert_eq!(status, StatusCode::OK, "{ticket}");
    let conversation = ticket["conversation"].as_array().unwrap();
    let at = |i: usize| conversation[i]["created_at"].clone();
    let id = |i: usize| conversation[i]["id"].clone();
    assert_eq!(
        ticket,
        json!({
            "number": number,
            "title": "Printer jams",
            "state": "waiting",
            "waiting_reason": "customer",
            "agreed_date": null,
            "topic": null,
            "created_at": ticket["created_at"],
            "updated_at": ticket["updated_at"],
            "conversation": [
                {"id": id(0), "direction": "inbound", "author": "someone@brightfield.test",
                    "yours": false, "automatic": false, "body": "It jams.",
                    "created_at": at(0)},
                {"id": id(1), "direction": "inbound", "author": "Ada Fenwright",
                    "yours": true, "automatic": false, "body": "It jams on every page.",
                    "created_at": at(1)},
                {"id": id(2), "direction": "outbound", "author": "Help desk",
                    "yours": false, "automatic": false, "body": "Please open tray 2.",
                    "created_at": at(2)},
                {"id": id(3), "direction": "inbound", "author": "kim@brightfield.test",
                    "yours": false, "automatic": false, "body": "Same here.",
                    "created_at": at(3)},
            ],
        })
    );
}

/// On a child, the conversation is the child's own: neither the parent's messages nor the
/// announcements sent from it to the key requesters of the child's customer.
#[sqlx::test]
async fn a_child_s_conversation_is_its_own(db: PgPool) {
    let desk = desk(&db).await;
    received(
        &db,
        desk.parent,
        "sara@northgate.test",
        "Sara",
        "The mail server is down.",
    )
    .await;
    let (status, answer) = desk
        .agent
        .call(
            "POST",
            &format!("/api/tickets/{}/announcements", desk.parent),
            Some(json!({"body": "The mail is back."})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    outbox_sends_everything(&db).await;

    let (status, child) = read(&desk.ada, desk.ada_child).await;
    assert_eq!(status, StatusCode::OK, "{child}");
    let bodies: Vec<&str> = child["conversation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["It jams."]);
}

/// The bodies of the conversation of ticket `number` as `client` reads it, with each one's
/// direction.
async fn conversation(client: &Client, number: i64) -> Vec<(String, String)> {
    let (status, ticket) = read(client, number).await;
    assert_eq!(status, StatusCode::OK, "{ticket}");
    ticket["conversation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["direction"].as_str().unwrap().to_owned(),
                m["body"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// Resolving a parent's children writes to each child's requester and to the key requesters of
/// each child's customer, each in a message of their own, on the child: the child's requester
/// reads the copy sent to them, once, and not the one sent to their customer's key requester.
#[sqlx::test]
async fn resolving_the_children_shows_the_requester_only_their_own_copy(db: PgPool) {
    let desk = desk(&db).await;
    let (status, answer) = desk
        .agent
        .call(
            "POST",
            &format!("/api/tickets/{}/resolve-children", desk.parent),
            Some(json!({"body": "The mail is back."})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let (status, child) = desk
        .agent
        .call("GET", &format!("/api/tickets/{}", desk.ada_child), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{child}");
    let mut copies: Vec<(&str, &str)> = child["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "message" && entry["direction"] == "outbound")
        .map(|m| {
            (
                m["to_address"].as_str().unwrap(),
                m["body_text"].as_str().unwrap(),
            )
        })
        .collect();
    copies.sort();
    assert_eq!(
        copies,
        [
            ("ada@brightfield.test", "The mail is back."),
            ("kim@brightfield.test", "The mail is back."),
        ],
        "Ada's copy and Kim's, both on Ada's child"
    );
    outbox_sends_everything(&db).await;

    assert_eq!(
        conversation(&desk.ada, desk.ada_child).await,
        [
            ("inbound".to_owned(), "It jams.".to_owned()),
            ("outbound".to_owned(), "The mail is back.".to_owned()),
        ]
    );
}

/// A reply on the requester's ticket that went only to someone else, such as a key requester of
/// their customer, is not shown to them: they never received it.
#[sqlx::test]
async fn a_reply_sent_only_to_someone_else_is_not_shown(db: PgPool) {
    let desk = desk(&db).await;
    // To Kim, Brightfield's key requester, at her contact address.
    reply_sent(
        &db,
        &desk,
        desk.ada_open,
        "kim@brightfield.test",
        "Kim, can you check the printer?",
    )
    .await;

    assert_eq!(
        conversation(&desk.ada, desk.ada_open).await,
        [("inbound".to_owned(), "It jams.".to_owned())]
    );
}

/// A reply on ticket `number`, by `desk`'s agent, to `to`, as the outbox keeps it once sent.
async fn reply_sent(db: &PgPool, desk: &Desk, number: i64, to: &str, body: &str) {
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, from_name, to_address,
                               author_id, subject, body_text, sent_at)
         SELECT $1, t.id, 'outbound', 'helpdesk@helpdesk.test', 'Help desk', $3, $4, t.title, $5,
                now()
         FROM tickets t WHERE t.number = $2",
    )
    .bind(Uuid::new_v4())
    .bind(number)
    .bind(to)
    .bind(desk.agent.agent)
    .bind(body)
    .execute(db)
    .await
    .unwrap();
}

/// What `desk`'s agent answers on `uri`, which must be `expected`.
async fn agent_does(
    desk: &Desk,
    method: &str,
    uri: &str,
    body: Option<Value>,
    expected: StatusCode,
) {
    let (status, answer) = desk.agent.call(method, uri, body).await;
    assert_eq!(status, expected, "{method} {uri}: {answer}");
}

/// Brightfield's tickets but the parents, the last changed first, as its key requester lists them:
/// Ada's, her colleague Kim's, and the one opened without a requester.
fn brightfield_s(desk: &Desk) -> Vec<i64> {
    vec![
        desk.ada_child,
        desk.ada_open,
        desk.ada_closed,
        desk.nobody_s_ticket,
        desk.kim_ticket,
    ]
}

/// A key requester lists every ticket of their customer: their own, their colleagues', and those
/// without a requester; none of another customer, nor a parent their customer's child is under.
#[sqlx::test]
async fn a_key_requester_lists_every_ticket_of_their_customer(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        listed(&desk.kim, "/api/portal/tickets").await,
        brightfield_s(&desk)
    );
    assert_eq!(
        listed(&desk.kim, "/api/portal/tickets?state=closed").await,
        [desk.ada_closed]
    );
}

/// Whose each ticket `client` lists at `uri` is, by number, in the list's order, and the customer
/// the list says it holds every ticket of.
async fn whose(client: &Client, uri: &str) -> (Value, Vec<(i64, Value)>) {
    let list = client.get(uri).await;
    let tickets = list["tickets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ticket| {
            (
                ticket["number"].as_i64().unwrap(),
                ticket["requester"].clone(),
            )
        })
        .collect();
    (list["customer"].clone(), tickets)
}

/// Names requester `id` `name`, as an agent corrects it.
async fn name(desk: &Desk, id: Uuid, name: &str) {
    agent_does(
        desk,
        "PUT",
        &format!("/api/requesters/{id}"),
        Some(json!({"name": name})),
        StatusCode::NO_CONTENT,
    )
    .await;
}

/// A key requester's list says it holds every ticket of their customer, and whose each ticket is:
/// theirs, a colleague's, by name or, for one without a name, by the address they registered
/// first, or nobody's.
#[sqlx::test]
async fn a_key_requester_s_list_says_whose_each_ticket_is(db: PgPool) {
    let desk = desk(&db).await;
    name(&desk, desk.ada_id, "Ada Brook").await;
    let ivo = testing::requester(&db, desk.brightfield, "ivo@brightfield.test").await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/requesters/{ivo}/addresses"),
        Some(json!({"address": "ivo.home@brightfield.test"})),
        StatusCode::NO_CONTENT,
    )
    .await;
    let ivo_s = ticket(&db, desk.brightfield, Some(ivo), "Badge reader").await;

    let ada = json!({"kind": "colleague", "name": "Ada Brook"});
    assert_eq!(
        whose(&desk.kim, "/api/portal/tickets").await,
        (
            json!("Brightfield"),
            vec![
                (
                    ivo_s,
                    json!({"kind": "colleague", "name": "ivo@brightfield.test"})
                ),
                (desk.ada_child, ada.clone()),
                (desk.ada_open, ada.clone()),
                (desk.ada_closed, ada),
                (desk.nobody_s_ticket, json!({"kind": "none"})),
                (desk.kim_ticket, json!({"kind": "you"})),
            ]
        )
    );
}

/// A colleague who departed still names their tickets in a key requester's list; one who has
/// neither a name nor an address left, their last address having passed to their new requester at
/// another customer, is a colleague without a name, and nothing of them at the other customer
/// shows.
#[sqlx::test]
async fn a_departed_colleague_is_named_while_they_have_a_name_or_an_address(db: PgPool) {
    let desk = desk(&db).await;
    name(&desk, desk.ada_id, "Ada Brook").await;
    let ivo = testing::requester(&db, desk.brightfield, "ivo@brightfield.test").await;
    let ivo_s = ticket(&db, desk.brightfield, Some(ivo), "Badge reader").await;
    for departing in [desk.ada_id, ivo] {
        agent_does(
            &desk,
            "POST",
            &format!("/api/requesters/{departing}/depart"),
            None,
            StatusCode::NO_CONTENT,
        )
        .await;
    }
    agent_does(
        &desk,
        "POST",
        &format!("/api/customers/{}/requesters", desk.oakmont),
        Some(json!({"email": "ivo@brightfield.test", "name": "Ivo Marsh"})),
        StatusCode::CREATED,
    )
    .await;

    let (customer, tickets) = whose(&desk.kim, "/api/portal/tickets?state=open").await;
    assert_eq!(customer, json!("Brightfield"));
    assert_eq!(
        tickets,
        [
            (ivo_s, json!({"kind": "colleague", "name": null})),
            (
                desk.ada_child,
                json!({"kind": "colleague", "name": "Ada Brook"})
            ),
            (
                desk.ada_open,
                json!({"kind": "colleague", "name": "Ada Brook"})
            ),
            (desk.nobody_s_ticket, json!({"kind": "none"})),
            (desk.kim_ticket, json!({"kind": "you"})),
        ]
    );
}

/// A key requester's list names their customer also when no ticket is in the states asked for.
#[sqlx::test]
async fn a_key_requester_s_empty_list_still_names_their_customer(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        whose(&desk.kim, "/api/portal/tickets?state=resolved").await,
        (json!("Brightfield"), vec![])
    );
}

/// A key requester reads every ticket of their customer; another customer's tickets and the
/// parents answer exactly as a ticket that does not exist.
#[sqlx::test]
async fn a_key_requester_reads_every_ticket_of_their_customer_and_nothing_of_another(db: PgPool) {
    let desk = desk(&db).await;
    for number in brightfield_s(&desk) {
        let (status, ticket) = read(&desk.kim, number).await;
        assert_eq!(status, StatusCode::OK, "{number}: {ticket}");
        assert_eq!(ticket["number"], number);
    }
    let missing = read(&desk.kim, MISSING).await;
    for (whose, number) in [
        ("another customer's", desk.otto_ticket),
        ("the help desk's own organization's", desk.sara_s_own),
        ("her colleague's child's parent", desk.parent),
        ("a parent that announced to her customer", desk.announcing),
    ] {
        assert_eq!(read(&desk.kim, number).await, missing, "{whose}");
    }
}

/// A parent ticket, which belongs to the help desk's own organization, is never shown to its key
/// requesters either, with a requester or without; its other tickets are, those without a
/// requester included.
#[sqlx::test]
async fn a_key_requester_never_sees_a_parent(db: PgPool) {
    let desk = desk(&db).await;
    let outage = ticket(&db, desk.northgate, None, "Network outage").await;
    let office_move = ticket(&db, desk.northgate, None, "Office move").await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/tickets/{}/parent", desk.kim_ticket),
        Some(json!({"parent_number": outage})),
        StatusCode::NO_CONTENT,
    )
    .await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/requesters/{}/key", desk.sara_id),
        Some(json!({})),
        StatusCode::NO_CONTENT,
    )
    .await;
    let mut seen = listed(&desk.sara, "/api/portal/tickets").await;
    seen.sort_unstable();
    assert_eq!(seen, [desk.sara_s_own, office_move]);
    let missing = read(&desk.sara, MISSING).await;
    for parent in [desk.parent, desk.announcing, outage] {
        assert_eq!(read(&desk.sara, parent).await, missing, "{parent}");
    }
    // The child stays its customer's key requester's to see.
    assert_eq!(read(&desk.kim, desk.kim_ticket).await.0, StatusCode::OK);
}

/// A requester who becomes a key requester sees every ticket of their customer from their next
/// request, in the session they already have, and their list says it is their customer's.
#[sqlx::test]
async fn becoming_a_key_requester_applies_from_the_next_request(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        listed(&desk.ada, "/api/portal/tickets").await,
        [desk.ada_child, desk.ada_open, desk.ada_closed]
    );
    assert_eq!(whose(&desk.ada, "/api/portal/tickets").await.0, json!(null));
    agent_does(
        &desk,
        "PUT",
        &format!("/api/requesters/{}/key", desk.ada_id),
        Some(json!({})),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        listed(&desk.ada, "/api/portal/tickets").await,
        brightfield_s(&desk)
    );
    assert_eq!(
        whose(&desk.ada, "/api/portal/tickets").await.0,
        json!("Brightfield")
    );
    for number in [desk.kim_ticket, desk.nobody_s_ticket] {
        assert_eq!(read(&desk.ada, number).await.0, StatusCode::OK, "{number}");
    }
}

/// A key requester who stops being one sees only their own tickets again from their next request,
/// in the session they already have: their colleagues' and those without a requester are not
/// found, and their list no longer names their customer.
#[sqlx::test]
async fn stopping_being_a_key_requester_applies_from_the_next_request(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        listed(&desk.kim, "/api/portal/tickets").await,
        brightfield_s(&desk)
    );
    agent_does(
        &desk,
        "DELETE",
        &format!("/api/requesters/{}/key", desk.kim_id),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        whose(&desk.kim, "/api/portal/tickets").await,
        (json!(null), vec![(desk.kim_ticket, json!({"kind": "you"}))])
    );
    let missing = read(&desk.kim, MISSING).await;
    for number in [desk.ada_open, desk.ada_child, desk.nobody_s_ticket] {
        assert_eq!(read(&desk.kim, number).await, missing, "{number}");
    }
    assert_eq!(read(&desk.kim, desk.kim_ticket).await.0, StatusCode::OK);
}

/// The conversation of ticket `number` as `client` reads it: each message's direction, whether it
/// is theirs, and its body.
async fn read_as(client: &Client, number: i64) -> Vec<(String, bool, String)> {
    let (status, ticket) = read(client, number).await;
    assert_eq!(status, StatusCode::OK, "{ticket}");
    ticket["conversation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["direction"].as_str().unwrap().to_owned(),
                m["yours"].as_bool().unwrap(),
                m["body"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

/// On a colleague's ticket, a key requester reads the messages received and the replies sent to
/// anyone of their customer, the colleague's and their own; theirs are only the messages they
/// wrote, and notes are never shown.
#[sqlx::test]
async fn a_key_requester_reads_the_conversation_of_a_colleague_s_ticket(db: PgPool) {
    let desk = desk(&db).await;
    let number = desk.ada_open;
    received(
        &db,
        number,
        "ada@brightfield.test",
        "Ada",
        "It jams on every page.",
    )
    .await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        Some(json!({"body": "Please open tray 2."})),
        StatusCode::ACCEPTED,
    )
    .await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/tickets/{number}/notes"),
        Some(json!({"body": "Tray 2 has a worn roller."})),
        StatusCode::CREATED,
    )
    .await;
    outbox_sends_everything(&db).await;
    received(&db, number, "kim@brightfield.test", "Kim", "Same here.").await;
    reply_sent(
        &db,
        &desk,
        number,
        "kim@brightfield.test",
        "Kim, which floor?",
    )
    .await;

    let message =
        |direction: &str, yours: bool, body: &str| (direction.to_owned(), yours, body.to_owned());
    assert_eq!(
        read_as(&desk.kim, number).await,
        [
            message("inbound", false, "It jams."),
            message("inbound", false, "It jams on every page."),
            message("outbound", false, "Please open tray 2."),
            message("inbound", true, "Same here."),
            message("outbound", false, "Kim, which floor?"),
        ]
    );
    // Ada never received the reply to Kim.
    assert_eq!(
        read_as(&desk.ada, number).await,
        [
            message("inbound", false, "It jams."),
            message("inbound", true, "It jams on every page."),
            message("outbound", false, "Please open tray 2."),
            message("inbound", false, "Same here."),
        ]
    );
}

/// A reply sent to several people is kept once for each of them; a key requester who reads more
/// than one of the copies reads the reply once: on a child whose children were resolved, and on a
/// ticket without a requester replied to its customer's key requesters.
#[sqlx::test]
async fn a_key_requester_reads_a_reply_sent_to_several_people_once(db: PgPool) {
    let desk = desk(&db).await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/tickets/{}/resolve-children", desk.parent),
        Some(json!({"body": "The mail is back."})),
        StatusCode::OK,
    )
    .await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/requesters/{}/key", desk.ada_id),
        Some(json!({})),
        StatusCode::NO_CONTENT,
    )
    .await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/tickets/{}/replies", desk.nobody_s_ticket),
        Some(json!({"body": "The disk was cleaned."})),
        StatusCode::ACCEPTED,
    )
    .await;
    outbox_sends_everything(&db).await;

    let message = |direction: &str, body: &str| (direction.to_owned(), body.to_owned());
    for (who, client) in [("Kim", &desk.kim), ("Ada", &desk.ada)] {
        assert_eq!(
            conversation(client, desk.ada_child).await,
            [
                message("inbound", "It jams."),
                message("outbound", "The mail is back.")
            ],
            "{who}"
        );
        assert_eq!(
            conversation(client, desk.nobody_s_ticket).await,
            [
                message("inbound", "It jams."),
                message("outbound", "The disk was cleaned.")
            ],
            "{who}"
        );
    }
}

/// Two replies the same agent sends with the same body, in two requests, are two replies: each is
/// read, though each was sent to several people, as on a ticket without a requester replied to
/// its customer's key requesters. Only the copies of one reply are read once.
#[sqlx::test]
async fn two_replies_with_the_same_body_are_both_read(db: PgPool) {
    let desk = desk(&db).await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/requesters/{}/key", desk.ada_id),
        Some(json!({})),
        StatusCode::NO_CONTENT,
    )
    .await;
    for _ in 0..2 {
        agent_does(
            &desk,
            "POST",
            &format!("/api/tickets/{}/replies", desk.nobody_s_ticket),
            Some(json!({"body": "Is the disk still full?"})),
            StatusCode::ACCEPTED,
        )
        .await;
    }
    outbox_sends_everything(&db).await;

    let message = |direction: &str, body: &str| (direction.to_owned(), body.to_owned());
    for (who, client) in [("Kim", &desk.kim), ("Ada", &desk.ada)] {
        assert_eq!(
            conversation(client, desk.nobody_s_ticket).await,
            [
                message("inbound", "It jams."),
                message("outbound", "Is the disk still full?"),
                message("outbound", "Is the disk still full?"),
            ],
            "{who}"
        );
    }
}

/// A ticket moved to the key requester's customer without its requester shows the key requester
/// the messages it received from an address that belongs to nobody, but not the replies sent to
/// the requester of the customer it came from: those reached nobody of the key requester's
/// customer.
#[sqlx::test]
async fn a_key_requester_does_not_read_replies_sent_to_another_customer(db: PgPool) {
    let desk = desk(&db).await;
    let number = desk.otto_ticket;
    agent_does(
        &desk,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        Some(json!({"body": "Otto, is it plugged in?"})),
        StatusCode::ACCEPTED,
    )
    .await;
    outbox_sends_everything(&db).await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/tickets/{number}/customer"),
        Some(json!({"customer_id": desk.brightfield, "requester": "remove"})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(
        conversation(&desk.kim, number).await,
        [("inbound".to_owned(), "It jams.".to_owned())]
    );
}

/// A ticket moved to the key requester's customer without its people hides from the key requester
/// what those people wrote, departed ones included: neither their messages nor their names or
/// addresses show. The messages of the key requester's customer's people still show, as do those
/// from an address that belongs to nobody, such as a supplier in copy.
#[sqlx::test]
async fn a_ticket_moved_without_its_people_hides_what_they_wrote(db: PgPool) {
    let desk = desk(&db).await;
    let una = testing::requester(&db, desk.oakmont, "una@oakmont.test").await;
    let number = desk.otto_ticket;
    received(
        &db,
        number,
        "otto@oakmont.test",
        "Otto Brandt",
        "The scanner is offline.",
    )
    .await;
    received(&db, number, "una@oakmont.test", "Una Varga", "Mine too.").await;
    agent_does(
        &desk,
        "POST",
        &format!("/api/requesters/{una}/depart"),
        None,
        StatusCode::NO_CONTENT,
    )
    .await;
    agent_does(
        &desk,
        "PUT",
        &format!("/api/tickets/{number}/customer"),
        Some(json!({"customer_id": desk.brightfield, "requester": "remove"})),
        StatusCode::OK,
    )
    .await;
    received(
        &db,
        number,
        "kim@brightfield.test",
        "Kim",
        "Ours is offline too.",
    )
    .await;
    received(
        &db,
        number,
        "parts@supplier.example.com",
        "Parts desk",
        "The new roller ships today.",
    )
    .await;

    let (status, ticket) = read(&desk.kim, number).await;
    assert_eq!(status, StatusCode::OK, "{ticket}");
    let read: Vec<(&str, &str)> = ticket["conversation"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["author"].as_str().unwrap(), m["body"].as_str().unwrap()))
        .collect();
    assert_eq!(
        read,
        [
            ("someone@brightfield.test", "It jams."),
            ("Kim", "Ours is offline too."),
            ("Parts desk", "The new roller ships today."),
        ]
    );
    let answer = ticket.to_string();
    for trace in ["Otto", "otto@", "Una", "una@"] {
        assert!(!answer.contains(trace), "{trace} in {answer}");
    }
}

/// A requester identified with the wrong customer, moved with their tickets, reads all of their own
/// messages before the move and after it, and the key requester of their new customer reads them
/// too. What a person of the customer they left wrote on their ticket no longer shows, to them, a
/// plain requester, as to that key requester.
#[sqlx::test]
async fn a_requester_moved_with_their_tickets_reads_all_of_their_own_messages(db: PgPool) {
    let desk = desk(&db).await;
    testing::requester(&db, desk.oakmont, "una@oakmont.test").await;
    let number = desk.otto_ticket;
    received(
        &db,
        number,
        "otto@oakmont.test",
        "Otto Brandt",
        "The scanner is offline.",
    )
    .await;
    received(&db, number, "una@oakmont.test", "Una Varga", "Mine too.").await;
    let message =
        |direction: &str, yours: bool, body: &str| (direction.to_owned(), yours, body.to_owned());
    let otto = Client::requester(&db, "otto@oakmont.test").await;
    assert_eq!(
        read_as(&otto, number).await,
        [
            message("inbound", false, "It jams."),
            message("inbound", true, "The scanner is offline."),
            message("inbound", false, "Mine too."),
        ]
    );

    agent_does(
        &desk,
        "PUT",
        &format!("/api/tickets/{number}/customer"),
        Some(json!({"customer_id": desk.brightfield, "requester": "move"})),
        StatusCode::OK,
    )
    .await;
    received(
        &db,
        number,
        "otto@oakmont.test",
        "Otto Brandt",
        "It is back on.",
    )
    .await;

    // The move ended his session: he signs in again.
    let otto = Client::requester(&db, "otto@oakmont.test").await;
    assert_eq!(
        read_as(&otto, number).await,
        [
            message("inbound", false, "It jams."),
            message("inbound", true, "The scanner is offline."),
            message("inbound", true, "It is back on."),
        ]
    );
    assert_eq!(
        read_as(&desk.kim, number).await,
        [
            message("inbound", false, "It jams."),
            message("inbound", false, "The scanner is offline."),
            message("inbound", false, "It is back on."),
        ]
    );
}

/// A ticket moved from the key requester's customer to another, without its requester or with
/// them, is no longer theirs to see: it answers as a ticket that does not exist, and the list
/// leaves it out.
#[sqlx::test]
async fn a_ticket_moved_to_another_customer_is_no_longer_seen_by_the_key_requester(db: PgPool) {
    let desk = desk(&db).await;
    let ivo = testing::requester(&db, desk.brightfield, "ivo@brightfield.test").await;
    let ivo_s = ticket(&db, desk.brightfield, Some(ivo), "Badge reader").await;
    let mut before = listed(&desk.kim, "/api/portal/tickets").await;
    before.sort_unstable();
    let mut expected = brightfield_s(&desk);
    expected.push(ivo_s);
    expected.sort_unstable();
    assert_eq!(before, expected);

    for (number, requester) in [(desk.ada_open, "remove"), (ivo_s, "move")] {
        agent_does(
            &desk,
            "PUT",
            &format!("/api/tickets/{number}/customer"),
            Some(json!({"customer_id": desk.oakmont, "requester": requester})),
            StatusCode::OK,
        )
        .await;
    }

    let missing = read(&desk.kim, MISSING).await;
    for number in [desk.ada_open, ivo_s] {
        assert_eq!(read(&desk.kim, number).await, missing, "{number}");
    }
    assert_eq!(
        listed(&desk.kim, "/api/portal/tickets").await,
        [
            desk.ada_child,
            desk.ada_closed,
            desk.nobody_s_ticket,
            desk.kim_ticket
        ]
    );
}
