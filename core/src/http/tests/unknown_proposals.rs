//! Stored proposals this version does not know: of another kind, or of a known kind with a content
//! this version cannot read. The ticket or the message opens all the same, for agents and add-ons,
//! with the proposal's content left out; an agent discards such a proposal and cannot accept it.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, addon, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// What accepting such a proposal answers.
const NOT_KNOWN: &str = "This version of the help desk does not know what the proposal does: \
                         discard it, or accept it once a version that knows it is installed.";

/// The Assistant, able to read tickets and to propose.
async fn assistant(db: &PgPool, api: &Client) -> Client {
    addon(db, api, "assistant", &["tickets:read", "proposals:write"]).await
}

/// Lets the database hold proposals of any kind on any target, as a newer version's migration
/// would for its own.
async fn as_a_newer_version(db: &PgPool) {
    sqlx::query(
        "ALTER TABLE proposals DROP CONSTRAINT proposals_kind_check,
                               DROP CONSTRAINT proposals_check1",
    )
    .execute(db)
    .await
    .unwrap();
}

#[derive(Clone, Copy)]
enum On {
    Ticket(i64),
    Message(Uuid),
}

/// The Assistant's open proposal as a newer version recorded it, which this one refuses to.
async fn recorded(db: &PgPool, on: On, kind: &str, content: Value) -> Uuid {
    let (number, message) = match on {
        On::Ticket(number) => (Some(number), None),
        On::Message(message) => (None, Some(message)),
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO proposals (id, addon_id, ticket_id, message_id, kind, content, rationale)
         SELECT $1, a.id, (SELECT id FROM tickets WHERE number = $2), $3, $4, $5,
                '{\"en\": \"Ada asked twice.\", \"it\": \"Ada ha chiesto due volte.\"}'
         FROM addons a WHERE a.name = 'assistant'",
    )
    .bind(id)
    .bind(number)
    .bind(message)
    .bind(kind)
    .bind(content)
    .execute(db)
    .await
    .unwrap();
    id
}

async fn decide(api: &Client, id: Uuid, decision: &str) -> (StatusCode, Value) {
    api.call("POST", &format!("/api/proposals/{id}/{decision}"), None)
        .await
}

async fn proposals(api: &Client, number: i64) -> Vec<Value> {
    api.get(&format!("/api/tickets/{number}")).await["proposals"]
        .as_array()
        .unwrap()
        .clone()
}

/// The proposal the inbox gives with its only message.
async fn inbox_proposal(api: &Client) -> Value {
    let inbox = api.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1, "{inbox}");
    inbox[0]["proposal"].clone()
}

/// A ticket opens with a proposal of a kind this version does not know beside its others, without
/// its content, for agents and on both routes add-ons read a ticket by. An agent who works tickets
/// cannot accept it, which leaves it open, and discards it.
#[sqlx::test]
async fn a_ticket_opens_with_a_proposal_of_an_unknown_kind(db: PgPool) {
    let admin = Client::new(&db).await;
    let assistant = assistant(&db, &admin).await;
    let opener = addon(
        &db,
        &admin,
        "watchtower",
        &["tickets:read", "tickets:write"],
    )
    .await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (status, opened) = opener
        .call(
            "POST",
            "/api/addon/tickets",
            Some(json!({"customer_id": brightfield, "title": "Disk full",
                        "description": "Full since 03:10.", "reference": "4711"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let number = opened["number"].as_i64().unwrap();
    let (status, json) = assistant
        .call(
            "POST",
            "/api/addon/proposals",
            Some(json!({"ticket_number": number,
                        "content": {"kind": "priority", "priority": "high"}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    as_a_newer_version(&db).await;
    let merge = recorded(
        &db,
        On::Ticket(number),
        "merge",
        json!({"kind": "merge", "into": 12}),
    )
    .await;
    let worker = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;

    let on_ticket = format!("/api/tickets/{number}");
    let for_addons = format!("/api/addon/tickets/{number}");
    for (reader, path) in [
        (&worker, on_ticket.as_str()),
        (&assistant, for_addons.as_str()),
        (&opener, "/api/addon/tickets/by-reference?reference=4711"),
    ] {
        let ticket = reader.get(path).await;
        assert_eq!(ticket["title"], "Disk full", "{path}");
        let shown = ticket["proposals"].as_array().unwrap();
        assert_eq!(shown.len(), 2, "{path}: {shown:?}");
        let unknown = shown.iter().find(|p| p["id"] == json!(merge)).unwrap();
        assert_eq!(unknown.get("content"), Some(&Value::Null), "{path}");
        assert_eq!(unknown["addon"], "assistant");
        assert_eq!(unknown["rationale"]["it"], "Ada ha chiesto due volte.");
        let known = shown.iter().find(|p| p["id"] != json!(merge)).unwrap();
        assert_eq!(
            known["content"],
            json!({"kind": "priority", "priority": "high"}),
            "{path}"
        );
    }

    let (status, json) = decide(&worker, merge, "accept").await;
    assert_eq!(
        (status, json["error"].as_str()),
        (StatusCode::CONFLICT, Some(NOT_KNOWN))
    );
    assert_eq!(proposals(&worker, number).await.len(), 2, "still open");
    let (status, json) = decide(&worker, merge, "discard").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let left = proposals(&worker, number).await;
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["content"]["kind"], "priority");
}

/// The inbox opens with a proposal of a kind this version does not know on a message, without its
/// content. Deciding on it needs the permission to sort the inbox, as every proposal on a message.
#[sqlx::test]
async fn the_inbox_opens_with_a_proposal_of_an_unknown_kind(db: PgPool) {
    let admin = Client::new(&db).await;
    assistant(&db, &admin).await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    as_a_newer_version(&db).await;
    let forward = recorded(
        &db,
        On::Message(message),
        "forward",
        json!({"kind": "forward", "to": "sales"}),
    )
    .await;
    let sorter = agent_with(
        &db,
        "sara@northgate.test",
        &[Permission::SortInbox],
        &CustomerAccess::All,
    )
    .await;
    let worker = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;

    let shown = inbox_proposal(&sorter).await;
    assert_eq!(shown["id"], json!(forward));
    assert_eq!(shown.get("content"), Some(&Value::Null));
    assert_eq!(shown["rationale"]["en"], "Ada asked twice.");

    for decision in ["accept", "discard"] {
        let (status, json) = decide(&worker, forward, decision).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{decision}: {json}");
    }
    let (status, json) = decide(&sorter, forward, "accept").await;
    assert_eq!(
        (status, json["error"].as_str()),
        (StatusCode::CONFLICT, Some(NOT_KNOWN))
    );
    assert_eq!(inbox_proposal(&sorter).await["id"], json!(forward));
    let (status, json) = decide(&sorter, forward, "discard").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(inbox_proposal(&sorter).await, Value::Null, "it waits on");
}

/// On a message with proposals this version does not know, of kinds that sort before and after
/// triage and recorded before and after it, the inbox gives the triage it knows; the others follow
/// once that one is discarded.
#[sqlx::test]
async fn an_unknown_proposal_does_not_hide_the_triage_of_a_message(db: PgPool) {
    let admin = Client::new(&db).await;
    let assistant = assistant(&db, &admin).await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    as_a_newer_version(&db).await;
    let on = On::Message(message);
    let before = recorded(&db, on, "forward", json!({"kind": "forward"})).await;
    let (status, json) = assistant
        .call(
            "POST",
            "/api/addon/proposals",
            Some(json!({"message_id": message,
                        "content": {"kind": "triage", "action": "discard"}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let triage: Uuid = json["id"].as_str().unwrap().parse().unwrap();
    let after = recorded(&db, on, "warn", json!({"kind": "warn"})).await;

    for expected in [triage, before, after] {
        assert_eq!(inbox_proposal(&admin).await["id"], json!(expected));
        let (status, json) = decide(&admin, expected, "discard").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    assert_eq!(inbox_proposal(&admin).await, Value::Null);
}

/// A known kind whose content a newer version wrote in its own way, or proposed on another target,
/// is as one of an unknown kind: the ticket and the inbox open without its content, also for an
/// agent limited to the customer, and it is discarded, not accepted.
#[sqlx::test]
async fn a_known_kind_with_a_content_this_version_cannot_read_is_not_known(db: PgPool) {
    let admin = Client::new(&db).await;
    assistant(&db, &admin).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    crate::customers::add_domain(&db, brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    crate::requesters::depart(&db, ada).await.unwrap();
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets, Permission::SortInbox],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    as_a_newer_version(&db).await;

    for (kind, content) in [
        (
            "priority",
            json!({"kind": "priority", "priority": "blocker"}),
        ),
        ("assets", json!({"kind": "assets", "asset_ids": "all"})),
        (
            "assets",
            json!({"kind": "assets", "asset_ids": [{"id": 7}]}),
        ),
        ("topic", json!({"kind": "topic", "topic_ids": []})),
        ("triage", json!({"kind": "triage", "action": "discard"})),
    ] {
        let id = recorded(&db, On::Ticket(number), kind, content.clone()).await;
        let shown = proposals(&admin, number).await;
        assert_eq!(shown[0]["id"], json!(id), "{content}");
        assert_eq!(shown[0]["content"], Value::Null, "{content}");
        assert_eq!(proposals(&limited, number).await, Vec::<Value>::new());
        for decision in ["accept", "discard"] {
            let (status, json) = decide(&limited, id, decision).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{content}: {json}");
        }
        let (status, json) = decide(&admin, id, "accept").await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::CONFLICT, Some(NOT_KNOWN)),
            "{content}"
        );
        let (status, json) = decide(&admin, id, "discard").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{content}: {json}");
    }
    for (kind, content) in [
        ("triage", json!({"kind": "triage", "action": "snooze"})),
        (
            "triage",
            json!({"kind": "triage", "action": "open_ticket", "customer_id": "BF-1"}),
        ),
        (
            "triage",
            json!({"kind": "triage", "action": "attach", "ticket_number": "T-1"}),
        ),
        ("priority", json!({"kind": "priority", "priority": "high"})),
    ] {
        let id = recorded(&db, On::Message(message), kind, content.clone()).await;
        let shown = inbox_proposal(&admin).await;
        assert_eq!(shown["id"], json!(id), "{content}");
        assert_eq!(shown["content"], Value::Null, "{content}");
        assert_eq!(inbox_proposal(&limited).await, Value::Null, "{content}");
        for decision in ["accept", "discard"] {
            let (status, json) = decide(&limited, id, decision).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{content}: {json}");
        }
        let (status, json) = decide(&admin, id, "accept").await;
        assert_eq!(
            (status, json["error"].as_str()),
            (StatusCode::CONFLICT, Some(NOT_KNOWN)),
            "{content}"
        );
        let (status, json) = decide(&admin, id, "discard").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{content}: {json}");
    }
}

/// What a proposal this version does not know names cannot be told, and its reason may tell it: an
/// agent limited to the customer reads the ticket and the message without it, and does not find
/// it, to accept and to discard alike.
#[sqlx::test]
async fn a_limited_agent_is_not_shown_a_proposal_of_an_unknown_kind(db: PgPool) {
    let admin = Client::new(&db).await;
    assistant(&db, &admin).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    crate::requesters::depart(&db, ada).await.unwrap();
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets, Permission::SortInbox],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    as_a_newer_version(&db).await;
    let merge = json!({"kind": "merge", "into": 12});
    let on_ticket = recorded(&db, On::Ticket(number), "merge", merge).await;
    let forward = json!({"kind": "forward", "to": "sales"});
    let on_message = recorded(&db, On::Message(message), "forward", forward).await;

    assert_eq!(proposals(&limited, number).await, Vec::<Value>::new());
    assert_eq!(inbox_proposal(&limited).await, Value::Null);
    for id in [on_ticket, on_message] {
        for decision in ["accept", "discard"] {
            let (status, json) = decide(&limited, id, decision).await;
            assert_eq!(
                (status, json["error"].as_str()),
                (StatusCode::NOT_FOUND, Some("Proposal not found."))
            );
        }
    }
    assert_eq!(proposals(&admin, number).await[0]["id"], json!(on_ticket));
    assert_eq!(inbox_proposal(&admin).await["id"], json!(on_message));
}

/// Only reading is tolerant: an add-on that proposes something of a kind this version does not
/// know, or without a content, is refused, and nothing is recorded.
#[sqlx::test]
async fn an_add_on_cannot_propose_an_unknown_kind(db: PgPool) {
    let admin = Client::new(&db).await;
    let assistant = assistant(&db, &admin).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    for content in [
        json!({"kind": "merge", "into": 12}),
        json!({"kind": "unknown"}),
        json!({"kind": "priority", "priority": "blocker"}),
        Value::Null,
    ] {
        let (status, _) = assistant
            .call(
                "POST",
                "/api/addon/proposals",
                Some(json!({"ticket_number": number, "content": content})),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{content}");
    }
    assert_eq!(proposals(&admin, number).await, Vec::<Value>::new());
}
