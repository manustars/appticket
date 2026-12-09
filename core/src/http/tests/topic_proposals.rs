//! The topic an add-on such as the Assistant proposes for a ticket that has none (ADR 0016,
//! docs/domain-rules.md "Topics"): add-ons read the topics agents can give, propose one of them,
//! and an agent who works tickets accepts it, which gives the ticket its topic as giving it by
//! hand does, or discards it. A proposal that no longer applies cannot be accepted.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Client, addon, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;
use crate::tickets::TicketState;

/// Adds a topic named `en` and `it` under `parent`, or at the top; its id.
async fn topic(api: &Client, parent: Option<&str>, en: &str, it: &str) -> String {
    let (status, json) = api
        .call(
            "POST",
            "/api/topics",
            Some(json!({"parent_id": parent, "names": {"en": en, "it": it}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Retires the topic `id` and, with it, the topics under it.
async fn retire(api: &Client, id: &str) {
    let (status, json) = api
        .call("POST", &format!("/api/topics/{id}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// Gives the ticket `number` the topic `id` by hand.
async fn set_topic(api: &Client, number: i64, id: &str) {
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/tickets/{number}/topic"),
            Some(json!({"topic_id": id})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// The Assistant, registered with the scopes it is given in its README.
async fn assistant(db: &PgPool, api: &Client) -> Client {
    addon(
        db,
        api,
        "assistant",
        &["directory:read", "tickets:read", "proposals:write"],
    )
    .await
}

/// The add-on proposes the topic `id` for the ticket `number`; the status and the answer.
async fn propose(assistant: &Client, number: i64, id: &str) -> (StatusCode, Value) {
    assistant
        .call(
            "POST",
            "/api/addon/proposals",
            Some(json!({
                "ticket_number": number,
                "content": {"kind": "topic", "topic_id": id},
                "rationale": {"en": "Ada cannot sign in since this morning.",
                              "it": "Ada non riesce ad accedere da stamattina."}
            })),
        )
        .await
}

/// The add-on proposes the topic `id` for the ticket `number`; the proposal's id.
async fn proposed(assistant: &Client, number: i64, id: &str) -> String {
    let (status, json) = propose(assistant, number, id).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// The open proposals on the ticket, as the agent `api` reads the ticket.
async fn proposals(api: &Client, number: i64) -> Vec<Value> {
    api.get(&format!("/api/tickets/{number}")).await["proposals"]
        .as_array()
        .unwrap()
        .clone()
}

async fn decide(api: &Client, id: &str, decision: &str) -> (StatusCode, Value) {
    api.call("POST", &format!("/api/proposals/{id}/{decision}"), None)
        .await
}

/// What a refused call answers: its status and its sentence.
fn refusal((status, json): (StatusCode, Value)) -> (StatusCode, String) {
    (
        status,
        json["error"].as_str().unwrap_or_default().to_owned(),
    )
}

/// Add-ons read the topics agents can give, at every level, with their path in each language,
/// hidden from requesters or not; retired ones are left out. Reading them needs `directory:read`.
#[sqlx::test]
async fn add_ons_read_the_topics_agents_can_give(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = topic(&admin, None, "Account", "Account").await;
    let unlock = topic(&admin, Some(&account), "Unlock", "Sblocco").await;
    let fax = topic(&admin, None, "Fax", "Fax").await;
    let toner = topic(&admin, Some(&fax), "Toner", "Toner").await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/topics/{mail}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": false})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    retire(&admin, &fax).await;

    let assistant = assistant(&db, &admin).await;
    assert_eq!(
        assistant.get("/api/addon/topics").await,
        json!([
            {"id": account, "path": {"en": "Account", "it": "Account"}},
            {"id": unlock, "path": {"en": "Account › Unlock", "it": "Account › Sblocco"}},
            {"id": mail, "path": {"en": "Mail", "it": "Posta"}},
        ]),
        "{toner} is retired with {fax}"
    );

    let reader = addon(&db, &admin, "reader", &["tickets:read"]).await;
    assert_eq!(
        refusal(reader.call("GET", "/api/addon/topics", None).await),
        (
            StatusCode::CONFLICT,
            "The add-on reader lacks the scope directory:read.".to_owned()
        )
    );
}

/// An agent who works tickets sees the proposed topic with its path in each language beside the
/// ticket's other proposals, and accepting it gives the ticket that topic; another proposal is
/// discarded and leaves the ticket without one.
#[sqlx::test]
async fn a_proposed_topic_is_accepted_or_discarded(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = topic(&admin, None, "Account", "Account").await;
    let unlock = topic(&admin, Some(&account), "Unlock", "Sblocco").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let accepted = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let discarded = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    let assistant = assistant(&db, &admin).await;
    let worker = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::All,
    )
    .await;

    let id = proposed(&assistant, accepted, &unlock).await;
    let shown = proposals(&worker, accepted).await;
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0]["id"], id);
    assert_eq!(
        shown[0]["content"],
        json!({"kind": "topic", "topic_id": unlock})
    );
    assert_eq!(
        shown[0]["topic"],
        json!({"id": unlock, "path": {"en": "Account › Unlock", "it": "Account › Sblocco"},
               "retired_at": null})
    );
    assert_eq!(
        shown[0]["rationale"]["it"],
        "Ada non riesce ad accedere da stamattina."
    );

    let (status, json) = decide(&worker, &id, "accept").await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["ticket_number"], accepted);
    let ticket = worker.get(&format!("/api/tickets/{accepted}")).await;
    assert_eq!(ticket["topic"]["id"], unlock);
    assert_eq!(ticket["proposals"], json!([]));

    let id = proposed(&assistant, discarded, &account).await;
    let (status, json) = decide(&worker, &id, "discard").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let ticket = worker.get(&format!("/api/tickets/{discarded}")).await;
    assert_eq!(ticket["topic"], Value::Null);
    assert_eq!(ticket["proposals"], json!([]));
}

/// The core refuses to record a topic proposal that does not apply: a retired topic, one that does
/// not exist, a ticket that has a topic and a closed ticket.
#[sqlx::test]
async fn a_topic_proposal_that_does_not_apply_is_refused(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let fax = topic(&admin, None, "Fax", "Fax").await;
    retire(&admin, &fax).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let open = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let with_topic = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    set_topic(&admin, with_topic, &mail).await;
    let closed = testing::ticket(&db, brightfield, None, "<three@brightfield.test>").await;
    testing::set_state(&db, closed, TicketState::Closed)
        .await
        .unwrap();
    let assistant = assistant(&db, &admin).await;

    assert_eq!(
        refusal(propose(&assistant, open, &fax).await),
        (
            StatusCode::CONFLICT,
            "The topic Fax is retired and is given to no more tickets: choose another one."
                .to_owned()
        )
    );
    assert_eq!(
        refusal(propose(&assistant, open, &uuid::Uuid::new_v4().to_string()).await).0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        refusal(propose(&assistant, with_topic, &mail).await),
        (
            StatusCode::CONFLICT,
            "The ticket already has a topic.".to_owned()
        )
    );
    assert_eq!(
        refusal(propose(&assistant, closed, &mail).await),
        (StatusCode::CONFLICT, "The ticket is closed.".to_owned())
    );
    for number in [open, with_topic, closed] {
        assert_eq!(proposals(&admin, number).await, Vec::<Value>::new());
    }
}

/// A topic proposal whose topic was retired since, or on a ticket that got a topic or was closed
/// since, cannot be accepted: the ticket stays as it is and the proposal stays for the agent to
/// discard.
#[sqlx::test]
async fn a_topic_proposal_that_no_longer_applies_is_not_accepted_but_discarded(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let printing = topic(&admin, None, "Printing", "Stampa").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let retired = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let given = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    let closed = testing::ticket(&db, brightfield, None, "<three@brightfield.test>").await;
    let assistant = assistant(&db, &admin).await;
    let on_retired = proposed(&assistant, retired, &printing).await;
    let on_given = proposed(&assistant, given, &printing).await;
    let on_closed = proposed(&assistant, closed, &mail).await;

    retire(&admin, &printing).await;
    set_topic(&admin, given, &mail).await;
    testing::set_state(&db, closed, TicketState::Closed)
        .await
        .unwrap();

    for (number, id, sentence, topic) in [
        (
            retired,
            &on_retired,
            "The topic Printing is retired and is given to no more tickets: choose another one.",
            Value::Null,
        ),
        (
            given,
            &on_given,
            "The ticket already has a topic.",
            json!(mail),
        ),
        (
            closed,
            &on_closed,
            "The ticket is closed; a closed ticket cannot change.",
            Value::Null,
        ),
    ] {
        assert_eq!(
            refusal(decide(&admin, id, "accept").await),
            (StatusCode::CONFLICT, sentence.to_owned()),
            "on #{number}"
        );
        let ticket = admin.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(ticket["topic"]["id"], topic, "on #{number}");
        assert_eq!(ticket["proposals"][0]["id"], json!(id), "on #{number}");

        let (status, json) = decide(&admin, id, "discard").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(proposals(&admin, number).await, Vec::<Value>::new());
    }
}

/// Deciding on a topic proposal needs the permission to work tickets, and a limited agent finds
/// none on a ticket of a customer outside their access.
#[sqlx::test]
async fn a_topic_proposal_needs_the_permission_to_work_tickets(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let assistant = assistant(&db, &admin).await;
    let id = proposed(&assistant, number, &mail).await;
    let replier = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::Reply],
        &CustomerAccess::All,
    )
    .await;
    let elsewhere = agent_with(
        &db,
        "otto@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![oakmont]),
    )
    .await;

    for decision in ["accept", "discard"] {
        assert_eq!(
            refusal(decide(&replier, &id, decision).await),
            (
                StatusCode::FORBIDDEN,
                "Your role does not allow working on tickets.".to_owned()
            )
        );
        assert_eq!(
            decide(&elsewhere, &id, decision).await.0,
            StatusCode::NOT_FOUND
        );
    }
    let ticket = admin.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["topic"], Value::Null);
    assert_eq!(ticket["proposals"][0]["id"], json!(id));
}
