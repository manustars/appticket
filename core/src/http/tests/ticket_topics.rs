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

/// Retires the topic `id` and, with it, the topics under it.
async fn retire(api: &Client, id: &str) {
    let (status, json) = api
        .call("POST", &format!("/api/topics/{id}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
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
    retire(&admin, &software).await;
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
        (on("state"), super::state_change("waiting")),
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
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/topics/{network}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": false})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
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

/// The numbers of the tickets the list gives for `query`, in every state, smallest first.
async fn listed(api: &Client, query: &str) -> Vec<i64> {
    let list = api.get(&format!("/api/tickets?{query}")).await;
    let mut numbers: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["number"].as_i64().unwrap())
        .collect();
    numbers.sort_unstable();
    numbers
}

/// Filtering the ticket list by a topic gives the tickets that have it or any topic under it, at
/// every level of the list, and no other: not those of a topic above or beside it, nor those
/// without one. A retired topic is filtered by as before, the topics under it with it, as its
/// tickets keep it.
#[sqlx::test]
async fn the_list_filters_by_a_topic_and_every_topic_under_it_retired_ones_included(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = topic(&admin, None, "Software", "Software").await;
    let installation = topic(&admin, Some(&software), "Installation", "Installazione").await;
    let office = topic(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    let problem = topic(&admin, Some(&software), "Problem", "Problema").await;
    let mail = topic(&admin, None, "Mail", "Posta").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mut numbers = Vec::new();
    for (n, id) in [&software, &installation, &office, &problem, &mail]
        .into_iter()
        .enumerate()
    {
        let message_id = format!("<{n}@brightfield.test>");
        let number = testing::ticket(&db, brightfield, None, &message_id).await;
        let (status, json) = set_topic(&admin, number, Some(id)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        numbers.push(number);
    }
    let [on_software, on_installation, on_office, on_problem, on_mail] = numbers[..] else {
        unreachable!()
    };
    let without = testing::ticket(&db, brightfield, None, "<none@brightfield.test>").await;
    testing::set_state(&db, on_office, TicketState::Closed)
        .await
        .unwrap();
    assert_eq!(
        listed(&admin, "").await,
        [
            on_software,
            on_installation,
            on_office,
            on_problem,
            on_mail,
            without
        ]
    );

    let expected = [
        (
            &software,
            vec![on_software, on_installation, on_office, on_problem],
        ),
        (&installation, vec![on_installation, on_office]),
        (&office, vec![on_office]),
        (&problem, vec![on_problem]),
        (&mail, vec![on_mail]),
    ];
    for (id, tickets) in &expected {
        assert_eq!(
            &listed(&admin, &format!("topic={id}")).await,
            tickets,
            "{id}"
        );
    }

    for (retired, why) in [
        (
            &installation,
            "once Installation, on the second level, is retired with Office suite",
        ),
        (
            &software,
            "once Software, on the first level, is retired with every topic under it",
        ),
    ] {
        retire(&admin, retired).await;
        for (id, tickets) in &expected {
            assert_eq!(
                &listed(&admin, &format!("topic={id}")).await,
                tickets,
                "{id}, {why}"
            );
        }
    }
}

/// A topic filter that is not a topic's id is a bad request saying so, as the other filters'; a
/// topic that does not exist has no tickets.
#[sqlx::test]
async fn a_malformed_topic_is_a_bad_request_and_an_unknown_one_has_no_tickets(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;

    assert_eq!(
        admin.call("GET", "/api/tickets?topic=Account", None).await,
        (
            StatusCode::BAD_REQUEST,
            json!({"error": "Topic must be a topic's id."})
        )
    );
    assert_eq!(
        admin
            .call(
                "GET",
                &format!("/api/tickets?topic={}", Uuid::new_v4()),
                None
            )
            .await,
        (StatusCode::OK, json!([]))
    );
}

/// An agent limited to some customers filtering by a topic gets only the tickets of those
/// customers that have it, as the list gives them every other ticket.
#[sqlx::test]
async fn a_limited_agent_filtering_by_a_topic_gets_only_tickets_within_their_access(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = topic(&admin, None, "Account", "Account").await;
    let unlock = topic(&admin, Some(&account), "Unlock", "Sblocco").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    let ours = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let theirs = testing::ticket(&db, oakmont, None, "<one@oakmont.test>").await;
    for number in [ours, theirs] {
        let (status, json) = set_topic(&admin, number, Some(&unlock)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    let limited = agent_with(
        &db,
        "lena@northgate.test",
        &[Permission::WorkTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    for id in [&account, &unlock] {
        let query = format!("topic={id}");
        assert_eq!(listed(&admin, &query).await, [ours, theirs], "{id}");
        assert_eq!(listed(&limited, &query).await, [ours], "{id}");
        assert_eq!(
            listed(&limited, &format!("{query}&customer={oakmont}")).await,
            Vec::<i64>::new(),
            "{id}"
        );
    }
}

/// Opens a ticket by hand for `customer`, with the requester at `requester` and the topic `topic`
/// when given, the topic left out otherwise; the status and the answer.
async fn open_by_hand(
    api: &Client,
    customer: Uuid,
    requester: Option<&str>,
    topic: Option<&str>,
) -> (StatusCode, Value) {
    let mut ticket = json!({
        "customer_id": customer,
        "title": "Cannot sign in",
        "requester_email": requester,
    });
    if let Some(topic) = topic {
        ticket["topic_id"] = json!(topic);
    }
    api.call("POST", "/api/tickets", Some(ticket)).await
}

/// A ticket opened by hand is given its topic as it is opened, at any level of the list, those
/// requesters do not see included, or none when the agent gives none. Opening tickets is enough,
/// as for the assets it is opened on: working on tickets, which setting the topic afterwards needs,
/// is not; reading the list to choose from needs nothing.
#[sqlx::test]
async fn a_ticket_opened_by_hand_is_given_its_topic_as_it_is_opened(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = topic(&admin, None, "Account", "Account").await;
    let unlock = topic(&admin, Some(&account), "Unlock", "Sblocco").await;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/topics/{account}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": false})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let brightfield = testing::customer(&db, "Brightfield").await;
    let opener = agent_with(
        &db,
        "olivia@northgate.test",
        &[Permission::OpenTickets],
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    assert_eq!(opener.get("/api/topics").await[0]["id"], account.as_str());

    for (id, path) in [
        (&account, json!({"en": "Account", "it": "Account"})),
        (
            &unlock,
            json!({"en": "Account › Unlock", "it": "Account › Sblocco"}),
        ),
    ] {
        let (status, json) = open_by_hand(&opener, brightfield, None, Some(id)).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
        let number = json["number"].as_i64().unwrap();
        let expected = json!({"id": id, "path": path, "retired_at": null});
        assert_eq!(ticket_topic(&opener, number).await, expected);
        assert_eq!(listed_topic(&opener, number).await, expected);
    }

    for given in [None, Some(Value::Null)] {
        let mut ticket = json!({"customer_id": brightfield, "title": "Printer jams"});
        if let Some(given) = given {
            ticket["topic_id"] = given;
        }
        let (status, json) = opener.call("POST", "/api/tickets", Some(ticket)).await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
        let number = json["number"].as_i64().unwrap();
        assert_eq!(ticket_topic(&opener, number).await, Value::Null);
    }
}

/// A topic that does not exist, a retired one and one that is not a topic's id refuse the ticket
/// opened by hand as they refuse setting the topic of a ticket afterwards, with the same status and
/// sentence; nothing is left of the ticket refused, not even the requester it would have
/// registered.
#[sqlx::test]
async fn opening_with_a_topic_is_refused_as_setting_it_later_and_leaves_nothing(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = topic(&admin, None, "Software", "Software").await;
    let installation = topic(&admin, Some(&software), "Installation", "Installazione").await;
    retire(&admin, &software).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let existing = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let requesters = || async {
        admin.get(&format!("/api/customers/{brightfield}")).await["requester_list"].clone()
    };
    let before = requesters().await;

    let unknown = Uuid::new_v4().to_string();
    for (id, why) in [
        (unknown.as_str(), "a topic that does not exist"),
        (installation.as_str(), "a topic retired with the one above"),
        (software.as_str(), "a retired topic"),
        ("Software", "no topic's id"),
    ] {
        let opened =
            open_by_hand(&admin, brightfield, Some("new@brightfield.test"), Some(id)).await;
        assert_ne!(opened.0, StatusCode::CREATED, "{why}: {}", opened.1);
        let later = admin
            .call(
                "PUT",
                &format!("/api/tickets/{existing}/topic"),
                Some(json!({"topic_id": id})),
            )
            .await;
        assert_eq!(opened, later, "{why}");
    }
    assert_eq!(
        refusal(open_by_hand(&admin, brightfield, None, Some(&installation)).await),
        (
            StatusCode::CONFLICT,
            "The topic Software › Installation is retired and is given to no more tickets: \
             choose another one."
                .to_owned()
        )
    );
    assert_eq!(
        refusal(open_by_hand(&admin, brightfield, None, Some(&unknown)).await),
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );

    assert_eq!(listed(&admin, "").await, [existing]);
    assert_eq!(requesters().await, before);
}
