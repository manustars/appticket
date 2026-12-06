//! A ticket's topic (ADR 0016, docs/domain-rules.md "Tickets" and "Topics"): agents who work
//! tickets set it at any level of the list, change it and remove it until the ticket is closed;
//! the ticket and the ticket list give it with its path in every language of the product.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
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

/// Gives the ticket `number` the topic `id`, or none; the status and the answer.
async fn set_topic(api: &Client, number: i64, id: Option<&str>) -> (StatusCode, Value) {
    api.call(
        "PUT",
        &format!("/api/tickets/{number}/topic"),
        Some(json!({"topic_id": id})),
    )
    .await
}

/// The topic of `ticket`, as an answer gives it: null for none, which the answer still names.
fn topic_of(ticket: &Value) -> Value {
    ticket
        .get("topic")
        .cloned()
        .unwrap_or_else(|| panic!("no topic given: {ticket}"))
}

/// The ticket's topic as the ticket gives it.
async fn ticket_topic(api: &Client, number: i64) -> Value {
    topic_of(&api.get(&format!("/api/tickets/{number}")).await)
}

/// The ticket's topic as the ticket list gives it.
async fn listed_topic(api: &Client, number: i64) -> Value {
    let list = api.get("/api/tickets").await;
    let ticket = list
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["number"] == number)
        .unwrap_or_else(|| panic!("ticket {number} not listed: {list}"));
    topic_of(ticket)
}

/// A ticket's topic is set at any level, changed and removed: the ticket and the ticket list give
/// it with its path in English and Italian, and a ticket without one gives none.
#[sqlx::test]
async fn a_topic_is_set_at_any_level_changed_and_removed(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = topic(&admin, None, "Account", "Account").await;
    let unlock = topic(&admin, Some(&account), "Unlock", "Sblocco").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;

    assert_eq!(ticket_topic(&admin, number).await, Value::Null);
    assert_eq!(listed_topic(&admin, number).await, Value::Null);

    for (id, path) in [
        (&account, json!({"en": "Account", "it": "Account"})),
        (
            &unlock,
            json!({"en": "Account › Unlock", "it": "Account › Sblocco"}),
        ),
    ] {
        let (status, json) = set_topic(&admin, number, Some(id)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let expected = json!({"id": id, "path": path, "retired_at": null});
        assert_eq!(ticket_topic(&admin, number).await, expected);
        assert_eq!(listed_topic(&admin, number).await, expected);
    }

    let (status, json) = set_topic(&admin, number, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(ticket_topic(&admin, number).await, Value::Null);
    assert_eq!(listed_topic(&admin, number).await, Value::Null);
}

/// What a refused call answers: its status and its sentence.
fn refusal((status, json): (StatusCode, Value)) -> (StatusCode, String) {
    (
        status,
        json["error"].as_str().unwrap_or_default().to_owned(),
    )
}

/// Retires the topic `id` and the topics under it, as retiring will once the list offers it.
async fn retire(db: &PgPool, id: &str) {
    sqlx::query(
        "WITH RECURSIVE under (id) AS (
             SELECT $1::uuid UNION ALL SELECT t.id FROM topics t JOIN under u ON t.parent_id = u.id
         )
         UPDATE topics SET retired_at = now() WHERE id IN (SELECT id FROM under)",
    )
    .bind(Uuid::parse_str(id).unwrap())
    .execute(db)
    .await
    .unwrap();
}

/// Setting, changing or removing a ticket's topic needs the permission to work tickets, and is
/// refused on a closed ticket; a topic that does not exist is not found. None of them changes the
/// topic.
#[sqlx::test]
async fn the_topic_needs_the_permission_to_work_tickets_and_a_ticket_not_closed(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let printing = topic(&admin, None, "Printing", "Stampa").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let closed = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    for ticket in [number, closed] {
        let (status, json) = set_topic(&admin, ticket, Some(&mail)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    testing::set_state(&db, closed, TicketState::Closed)
        .await
        .unwrap();
    let replier = agent_with(
        &db,
        "rita@northgate.test",
        &[Permission::Reply],
        &CustomerAccess::All,
    )
    .await;

    for id in [Some(printing.as_str()), None] {
        assert_eq!(
            refusal(set_topic(&replier, number, id).await),
            (
                StatusCode::FORBIDDEN,
                "Your role does not allow working on tickets.".to_owned()
            )
        );
        assert_eq!(
            refusal(set_topic(&admin, closed, id).await),
            (
                StatusCode::CONFLICT,
                "The ticket is closed; a closed ticket cannot change.".to_owned()
            )
        );
    }
    assert_eq!(
        refusal(set_topic(&admin, number, Some(&Uuid::new_v4().to_string())).await),
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );
    for ticket in [number, closed] {
        assert_eq!(
            admin.get(&format!("/api/tickets/{ticket}")).await["topic"]["id"],
            mail.as_str()
        );
    }
}

/// A retired topic is given to no ticket, with a sentence naming it; a ticket that already has it
/// keeps it while it changes otherwise, and is given it again unchanged, until it gets another.
#[sqlx::test]
async fn a_retired_topic_is_refused_as_a_new_value_and_kept_where_it_is(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = topic(&admin, None, "Software", "Software").await;
    let installation = topic(&admin, Some(&software), "Installation", "Installazione").await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let holding = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let other = testing::ticket(&db, brightfield, None, "<two@brightfield.test>").await;
    let (status, json) = set_topic(&admin, holding, Some(&installation)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    retire(&db, &software).await;
    let retired = "The topic Software › Installation is retired and is given to no more tickets: \
                   choose another one."
        .to_owned();

    assert_eq!(
        refusal(set_topic(&admin, other, Some(&installation)).await),
        (StatusCode::CONFLICT, retired.clone())
    );
    assert_eq!(ticket_topic(&admin, other).await, Value::Null);

    let on = |action: &str| format!("/api/tickets/{holding}/{action}");
    for (uri, body) in [
        (on("priority"), json!({"priority": "high"})),
        (on("state"), json!({"state": "waiting"})),
        (on("topic"), json!({"topic_id": installation})),
    ] {
        let (status, json) = admin.call("PUT", &uri, Some(body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {json}");
    }
    let kept = admin.get(&format!("/api/tickets/{holding}")).await["topic"].clone();
    assert_eq!(kept["id"], installation.as_str());
    assert_eq!(kept["path"]["en"], "Software › Installation");
    assert!(kept["retired_at"].is_string(), "{kept}");

    let (status, json) = set_topic(&admin, holding, Some(&mail)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        refusal(set_topic(&admin, holding, Some(&installation)).await),
        (StatusCode::CONFLICT, retired)
    );
    assert_eq!(
        admin.get(&format!("/api/tickets/{holding}")).await["topic"]["id"],
        mail.as_str()
    );
}

/// Agents choose among every active topic, those requesters do not see included; so does an agent
/// limited to some customers, who reads the list of topics, on a ticket within their access.
#[sqlx::test]
async fn agents_choose_among_all_active_topics_those_hidden_from_requesters_included(db: PgPool) {
    let admin = Client::new(&db).await;
    let network = topic(&admin, None, "Network", "Rete").await;
    let firewall = topic(
        &admin,
        Some(&network),
        "Firewall rule",
        "Regola del firewall",
    )
    .await;
    sqlx::query("UPDATE topics SET seen_by_requesters = false WHERE id = $1")
        .bind(Uuid::parse_str(&network).unwrap())
        .execute(&db)
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let list = limited.get("/api/topics").await;
    assert_eq!(list[0]["id"], network.as_str(), "{list}");
    assert_eq!(list[0]["seen_by_requesters"], false, "{list}");
    assert_eq!(list[0]["children"][0]["id"], firewall.as_str(), "{list}");
    for id in [&network, &firewall] {
        let (status, json) = set_topic(&limited, number, Some(id)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(
            limited.get(&format!("/api/tickets/{number}")).await["topic"]["id"],
            id.as_str()
        );
    }
}

/// Setting the topic is an agent's work on the ticket, as setting its priority is: the add-on that
/// opened the ticket, without a topic even when it names one, reads that an agent has worked on
/// it, and the topic they gave it, and the ticket's last change moves.
#[sqlx::test]
async fn an_addon_opens_without_a_topic_and_setting_one_is_an_agents_work(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = crate::addons::register(
        &db,
        "watchtower",
        "http://127.0.0.1:9",
        &[],
        &[
            crate::addons::TICKETS_READ.into(),
            crate::addons::TICKETS_WRITE.into(),
        ],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &watchtower.token, admin.agent);
    let (status, opened) = bot
        .call(
            "POST",
            "/api/addon/tickets",
            Some(
                json!({"customer_id": brightfield, "title": "Mail relay queue growing",
                        "topic_id": mail}),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let number = opened["number"].as_i64().unwrap();
    let ticket = format!("/api/tickets/{number}");
    let read = bot.get(&format!("/api/addon/tickets/{number}")).await;
    assert_eq!(topic_of(&read), Value::Null, "{read}");
    assert_eq!(read["worked_on_by_agent"], false, "{read}");
    let before = admin.get(&ticket).await["updated_at"].clone();

    let (status, json) = set_topic(&admin, number, Some(&mail)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let read = bot.get(&format!("/api/addon/tickets/{number}")).await;
    assert_eq!(read["worked_on_by_agent"], true, "{read}");
    assert_eq!(
        topic_of(&read),
        json!({"id": mail, "path": {"en": "Mail", "it": "Posta"}, "retired_at": null})
    );
    let after = admin.get(&ticket).await["updated_at"].clone();
    assert!(
        after.as_str().unwrap() > before.as_str().unwrap(),
        "{before} then {after}"
    );
}

/// A ticket moved to another customer keeps its topic.
#[sqlx::test]
async fn a_ticket_moved_to_another_customer_keeps_its_topic(db: PgPool) {
    let admin = Client::new(&db).await;
    let printing = topic(&admin, None, "Printing", "Stampa").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let (status, json) = set_topic(&admin, number, Some(&printing)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/tickets/{number}/customer"),
            Some(json!({"customer_id": oakmont, "requester": "remove"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let moved = admin.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(moved["customer"]["name"], "Oakmont", "{moved}");
    assert_eq!(moved["topic"]["id"], printing.as_str(), "{moved}");
}
