//! A requester opens a ticket of their own in the portal (docs/domain-rules.md, "Portal"; ADR
//! 0017): for their customer, with a title, a message and a topic offered to requesters, at any
//! level, and optionally one active asset they hold. It skips the inbox, no e-mail confirms it, and
//! agents' replies go to the address the requester signed in with until they write on it by
//! e-mail. A topic or an asset they are not offered answers as one that does not exist.

use axum::http::StatusCode;
use lettre::transport::stub::AsyncStubTransport;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::Client;
use super::portal_sessions::signed_out;
use crate::customer_access::CustomerAccess;
use crate::testing;

/// The address Ada signs in with: her second, so that a reply going there is no default.
const SIGNED_IN_WITH: &str = "ada.fenwright@brightfield.test";

/// Brightfield with Ada, signed in to the portal with her second address, and Kim; Oakmont with
/// Otto. The topics Account › Unlock › Locked out, all offered to requesters; Hardware, hidden
/// from them, with Printer under it, marked for them; Telephony, retired. Ada holds a laptop, and
/// a tablet that is retired; Kim holds a laptop, and Oakmont has a scanner.
struct Desk {
    agent: Client,
    ada: Client,
    ada_id: Uuid,
    brightfield: Uuid,
    oakmont: Uuid,
    account: String,
    unlock: String,
    locked_out: String,
    hardware: String,
    printer: String,
    telephony: String,
    ada_s_laptop: Uuid,
    ada_s_tablet: Uuid,
    kim_s_laptop: Uuid,
    oakmont_s_scanner: Uuid,
}

/// Adds a topic named `en` and `it` under `parent`, or at the top; its id.
async fn topic(agent: &Client, parent: Option<&str>, en: &str, it: &str) -> String {
    let (status, json) = agent
        .call(
            "POST",
            "/api/topics",
            Some(json!({"parent_id": parent, "names": {"en": en, "it": it}})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    json["id"].as_str().unwrap().to_owned()
}

/// Calls the agents' API and expects `expected`.
async fn agent_does(agent: &Client, method: &str, uri: &str, body: Value, expected: StatusCode) {
    let (status, answer) = agent.call(method, uri, Some(body)).await;
    assert_eq!(status, expected, "{method} {uri}: {answer}");
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    crate::requesters::add_address(db, ada, SIGNED_IN_WITH, &CustomerAccess::All)
        .await
        .unwrap();
    sqlx::query("UPDATE requesters SET name = 'Ada Fenwright' WHERE id = $1")
        .bind(ada)
        .execute(db)
        .await
        .unwrap();
    let kim = testing::requester(db, brightfield, "kim@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;

    let agent = Client::new(db).await;
    let account = topic(&agent, None, "Account", "Account").await;
    let unlock = topic(&agent, Some(&account), "Unlock", "Sblocco").await;
    let locked_out = topic(&agent, Some(&unlock), "Locked out", "Bloccato fuori").await;
    let hardware = topic(&agent, None, "Hardware", "Hardware").await;
    let printer = topic(&agent, Some(&hardware), "Printer", "Stampante").await;
    let telephony = topic(&agent, None, "Telephony", "Telefonia").await;
    hide(&agent, &hardware).await;
    agent_does(
        &agent,
        "POST",
        &format!("/api/topics/{telephony}/retire"),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;

    let ada_s_laptop = testing::held_asset(db, brightfield, "Laptop", "lap-ada", ada).await;
    let ada_s_tablet = testing::held_asset(db, brightfield, "Tablet", "tab-ada", ada).await;
    crate::catalog::retire_asset(db, ada_s_tablet)
        .await
        .unwrap();
    let kim_s_laptop = testing::held_asset(db, brightfield, "Laptop", "lap-kim", kim).await;
    let oakmont_s_scanner = testing::held_asset(db, oakmont, "Scanner", "scan-01", otto).await;

    Desk {
        agent,
        ada: Client::requester(db, SIGNED_IN_WITH).await,
        ada_id: ada,
        brightfield,
        oakmont,
        account,
        unlock,
        locked_out,
        hardware,
        printer,
        telephony,
        ada_s_laptop,
        ada_s_tablet,
        kim_s_laptop,
        oakmont_s_scanner,
    }
}

/// What the portal answers `client` opening a ticket with `body`.
async fn open(client: &Client, body: Value) -> (StatusCode, Value) {
    client.call("POST", "/api/portal/tickets", Some(body)).await
}

/// A ticket titled `title` with the topic `topic` and, when given, the asset `asset`.
fn new_ticket(title: &str, topic: &str, asset: Option<Uuid>) -> Value {
    json!({
        "title": title,
        "message": "The screen says the account is locked.",
        "topic_id": topic,
        "asset_id": asset,
    })
}

/// Opens a ticket as `client`, which must succeed; its number.
async fn opened(client: &Client, body: Value) -> i64 {
    let (status, answer) = open(client, body).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    answer["number"].as_i64().unwrap()
}

/// The ticket opened in the portal is the requester's, of their customer, with normal priority,
/// open, with the topic and the asset chosen, and its first message, written in the portal from the
/// address they signed in with, is the one received; agents see it as any other ticket.
#[sqlx::test]
async fn a_requester_opens_a_ticket_of_their_own(db: PgPool) {
    let desk = desk(&db).await;
    let number = opened(
        &desk.ada,
        json!({
            "title": "  Cannot sign in  ",
            "message": "  The screen says the account is locked.  ",
            "topic_id": desk.unlock,
            "asset_id": desk.ada_s_laptop,
            // Nobody chooses these in the portal: they are ignored.
            "priority": "urgent",
            "customer_id": desk.oakmont,
            "requester_email": "kim@brightfield.test",
        }),
    )
    .await;

    let ticket = desk.agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["title"], "Cannot sign in");
    assert_eq!(ticket["state"], "open");
    assert_eq!(ticket["priority"], "normal");
    assert_eq!(ticket["customer"]["id"], desk.brightfield.to_string());
    assert_eq!(ticket["requester"]["id"], desk.ada_id.to_string());
    assert_eq!(ticket["requester"]["email"], SIGNED_IN_WITH);
    assert_eq!(ticket["topic"]["id"], desk.unlock);
    assert_eq!(
        ticket["topic"]["path"],
        json!({"en": "Account › Unlock", "it": "Account › Sblocco"})
    );
    let assets: Vec<&Value> = ticket["assets"].as_array().unwrap().iter().collect();
    assert_eq!(assets.len(), 1, "{ticket}");
    assert_eq!(assets[0]["id"], desk.ada_s_laptop.to_string());
    assert_eq!(ticket["worked_on_by_agent"], false);
    assert_eq!(ticket["opened_by_addon"], Value::Null);
    let timeline = ticket["timeline"].as_array().unwrap();
    assert_eq!(timeline.len(), 1, "{ticket}");
    let message = &timeline[0];
    assert_eq!(message["kind"], "message", "{message}");
    assert_eq!(message["direction"], "inbound");
    assert_eq!(message["from_address"], SIGNED_IN_WITH);
    assert_eq!(message["from_name"], "Ada Fenwright");
    assert_eq!(message["subject"], "Cannot sign in");
    assert_eq!(
        message["body_text"],
        "The screen says the account is locked."
    );
    assert_eq!(message["written_in_portal"], true);

    // In the portal it is among her tickets, with its topic in each language, and its message is
    // hers.
    let listed = desk.ada.get("/api/portal/tickets").await;
    let listed = &listed["tickets"];
    assert_eq!(listed[0]["number"], number, "{listed}");
    assert_eq!(listed[0]["requester"], json!({"kind": "you"}));
    assert_eq!(
        listed[0]["topic"],
        json!({"en": "Account › Unlock", "it": "Account › Sblocco"})
    );
    let read = desk.ada.get(&format!("/api/portal/tickets/{number}")).await;
    let conversation = read["conversation"].as_array().unwrap();
    assert_eq!(conversation.len(), 1, "{read}");
    assert_eq!(conversation[0]["author"], "Ada Fenwright");
    assert_eq!(conversation[0]["yours"], true);
    assert_eq!(
        conversation[0]["body"],
        "The screen says the account is locked."
    );
}

/// A message received by e-mail is not marked as written in the portal.
#[sqlx::test]
async fn a_message_received_by_e_mail_is_not_written_in_the_portal(db: PgPool) {
    let desk = desk(&db).await;
    let number = testing::ticket(&db, desk.brightfield, Some(desk.ada_id), "<m1@test>").await;
    let ticket = desk.agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(
        ticket["timeline"][0]["written_in_portal"], false,
        "{ticket}"
    );
}

/// The topic can be at any level of the list, and the asset is optional.
#[sqlx::test]
async fn the_topic_is_at_any_level_and_the_asset_optional(db: PgPool) {
    let desk = desk(&db).await;
    for topic in [&desk.account, &desk.unlock, &desk.locked_out] {
        let number = opened(&desk.ada, new_ticket("Cannot sign in", topic, None)).await;
        let ticket = desk.agent.get(&format!("/api/tickets/{number}")).await;
        assert_eq!(&ticket["topic"]["id"], topic, "{ticket}");
        assert_eq!(ticket["assets"], json!([]), "{ticket}");
    }
}

/// The ids of the tickets of `customer` agents see.
async fn tickets_of(agent: &Client, customer: Uuid) -> Vec<i64> {
    agent
        .get(&format!("/api/tickets?customer={customer}"))
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["number"].as_i64().unwrap())
        .collect()
}

/// A topic hidden from requesters, one under a hidden topic, a retired one and one that does not
/// exist answer alike, as a topic that does not exist, and open nothing; a ticket without a topic
/// is malformed.
#[sqlx::test]
async fn only_a_topic_offered_to_requesters_is_taken(db: PgPool) {
    let desk = desk(&db).await;
    let not_found = (StatusCode::NOT_FOUND, json!({"error": "Topic not found."}));
    for (which, topic) in [
        ("hidden", desk.hardware.clone()),
        ("under a hidden one", desk.printer.clone()),
        ("retired", desk.telephony.clone()),
        ("missing", Uuid::new_v4().to_string()),
    ] {
        assert_eq!(
            open(&desk.ada, new_ticket("Cannot print", &topic, None)).await,
            not_found,
            "{which}"
        );
    }
    let (status, _) = open(
        &desk.ada,
        json!({"title": "Cannot print", "message": "It jams."}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(tickets_of(&desk.agent, desk.brightfield).await, [0i64; 0]);
}

/// An asset that is retired, held by a colleague, of another customer or that does not exist
/// answers alike, as an asset that does not exist, and opens nothing.
#[sqlx::test]
async fn only_an_active_asset_the_requester_holds_is_taken(db: PgPool) {
    let desk = desk(&db).await;
    let not_found = (StatusCode::NOT_FOUND, json!({"error": "Asset not found."}));
    for (which, asset) in [
        ("retired", desk.ada_s_tablet),
        ("a colleague's", desk.kim_s_laptop),
        ("another customer's", desk.oakmont_s_scanner),
        ("missing", Uuid::new_v4()),
    ] {
        assert_eq!(
            open(&desk.ada, new_ticket("Broken", &desk.unlock, Some(asset))).await,
            not_found,
            "{which}"
        );
    }
    assert_eq!(tickets_of(&desk.agent, desk.brightfield).await, [0i64; 0]);
    assert_eq!(tickets_of(&desk.agent, desk.oakmont).await, [0i64; 0]);
}

/// A ticket needs a title and a message.
#[sqlx::test]
async fn a_ticket_needs_a_title_and_a_message(db: PgPool) {
    let desk = desk(&db).await;
    let (status, answer) = open(&desk.ada, new_ticket("  ", &desk.unlock, None)).await;
    assert_eq!(
        (status, answer),
        (
            StatusCode::CONFLICT,
            json!({"error": "A ticket needs a title."})
        )
    );
    let (status, answer) = open(
        &desk.ada,
        json!({"title": "Cannot sign in", "message": " \n ", "topic_id": desk.unlock}),
    )
    .await;
    assert_eq!(
        (status, answer),
        (
            StatusCode::CONFLICT,
            json!({"error": "A ticket needs a message saying what is needed."})
        )
    );
    assert_eq!(tickets_of(&desk.agent, desk.brightfield).await, [0i64; 0]);
}

/// A requester who departed, or whose customer was offboarded, is signed out and opens nothing.
#[sqlx::test]
async fn a_departed_requester_or_one_of_an_offboarded_customer_opens_nothing(db: PgPool) {
    let desk = desk(&db).await;
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/requesters/{}/depart", desk.ada_id),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        open(&desk.ada, new_ticket("Cannot sign in", &desk.unlock, None)).await,
        signed_out()
    );

    let kim = Client::requester(&db, "kim@brightfield.test").await;
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/customers/{}/offboard", desk.brightfield),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(
        open(&kim, new_ticket("Cannot sign in", &desk.unlock, None)).await,
        signed_out()
    );
    assert_eq!(tickets_of(&desk.agent, desk.brightfield).await, [0i64; 0]);
}

/// A ticket opened while the requester departs waits for the departure and is refused, as signed
/// out: opening takes the requester's customer, then the requester, as every change to them does.
#[sqlx::test]
async fn a_ticket_opened_while_the_requester_departs_is_refused(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        open_while_the_requester_departs(db),
    )
    .await
    .expect("the opening and the departure did not end in time");
}

async fn open_while_the_requester_departs(db: PgPool) {
    let Desk {
        agent,
        ada,
        ada_id,
        brightfield,
        unlock,
        ..
    } = desk(&db).await;
    let agent = std::sync::Arc::new(agent);
    // Another change holds Ada, so that her departure waits once it has her customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada_id)
        .execute(&mut *holding)
        .await
        .unwrap();
    let departing = tokio::spawn({
        let agent = agent.clone();
        async move {
            agent
                .call("POST", &format!("/api/requesters/{ada_id}/depart"), None)
                .await
        }
    });
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the departure did not wait for Ada"
    );
    let opening =
        tokio::spawn(async move { open(&ada, new_ticket("Cannot sign in", &unlock, None)).await });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the opening did not wait for the departure"
    );
    holding.commit().await.unwrap();

    let (departed, why) = departing.await.unwrap();
    assert_eq!(departed, StatusCode::NO_CONTENT, "{why}");
    assert_eq!(opening.await.unwrap(), signed_out());
    assert_eq!(tickets_of(&agent, brightfield).await, [0i64; 0]);
}

/// Offboarding the customer while a ticket is being opened waits for the ticket, which is opened,
/// and then ends the requester's session: the next ticket is refused, as signed out.
#[sqlx::test]
async fn offboarding_the_customer_waits_for_a_ticket_being_opened(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        offboard_while_a_ticket_is_opened(db),
    )
    .await
    .expect("the opening and the offboarding did not end in time");
}

async fn offboard_while_a_ticket_is_opened(db: PgPool) {
    let Desk {
        agent,
        ada,
        ada_id,
        brightfield,
        unlock,
        ..
    } = desk(&db).await;
    let (agent, ada) = (std::sync::Arc::new(agent), std::sync::Arc::new(ada));
    // Another change holds Ada, so that the opening waits once it has her customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada_id)
        .execute(&mut *holding)
        .await
        .unwrap();
    let opening = tokio::spawn({
        let (ada, unlock) = (ada.clone(), unlock.clone());
        async move { open(&ada, new_ticket("Cannot sign in", &unlock, None)).await }
    });
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the opening did not wait for Ada"
    );
    let offboarding = tokio::spawn({
        let agent = agent.clone();
        async move {
            agent
                .call(
                    "POST",
                    &format!("/api/customers/{brightfield}/offboard"),
                    None,
                )
                .await
        }
    });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the offboarding did not wait for the opening"
    );
    holding.commit().await.unwrap();

    let (status, answer) = opening.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let (offboarded, why) = offboarding.await.unwrap();
    assert_eq!(offboarded, StatusCode::NO_CONTENT, "{why}");
    assert_eq!(
        tickets_of(&agent, brightfield).await,
        [answer["number"].as_i64().unwrap()]
    );
    assert_eq!(
        open(&ada, new_ticket("Still locked", &unlock, None)).await,
        signed_out()
    );
}

/// Hides `topic` from requesters through the agents' API, which must succeed.
async fn hide(agent: &Client, topic: &str) {
    let (status, answer) = agent
        .call(
            "PUT",
            &format!("/api/topics/{topic}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": false})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{answer}");
}

/// A ticket being opened when the topic above its own is hidden from requesters sees it, and is
/// refused as with a topic that does not exist: the topics are read once the requester is taken.
#[sqlx::test]
async fn a_ticket_opened_while_its_topic_is_hidden_is_refused(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        open_while_the_topic_is_hidden(db),
    )
    .await
    .expect("the opening did not end in time");
}

async fn open_while_the_topic_is_hidden(db: PgPool) {
    let Desk {
        agent,
        ada,
        ada_id,
        brightfield,
        account,
        locked_out,
        ..
    } = desk(&db).await;
    // Another change holds Ada, so that the opening waits once it has her customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada_id)
        .execute(&mut *holding)
        .await
        .unwrap();
    let opening =
        tokio::spawn(
            async move { open(&ada, new_ticket("Cannot sign in", &locked_out, None)).await },
        );
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the opening did not wait for Ada"
    );
    hide(&agent, &account).await;
    holding.commit().await.unwrap();

    assert_eq!(
        opening.await.unwrap(),
        (StatusCode::NOT_FOUND, json!({"error": "Topic not found."}))
    );
    assert_eq!(tickets_of(&agent, brightfield).await, [0i64; 0]);
}

/// Hiding the topic above a ticket's own while the ticket is being opened waits for the ticket,
/// which is opened with it: opening takes the topics from the top of the list down, after the
/// requester's assets.
#[sqlx::test]
async fn hiding_a_topic_waits_for_a_ticket_being_opened_under_it(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        hide_while_a_ticket_is_opened(db),
    )
    .await
    .expect("the opening and the hiding did not end in time");
}

async fn hide_while_a_ticket_is_opened(db: PgPool) {
    let Desk {
        agent,
        ada,
        brightfield,
        account,
        unlock,
        locked_out,
        ..
    } = desk(&db).await;
    let agent = std::sync::Arc::new(agent);
    // Another change holds Unlock, so that the opening waits once it has Account above it.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM topics WHERE id = $1::uuid FOR UPDATE")
        .bind(&unlock)
        .execute(&mut *holding)
        .await
        .unwrap();
    let opening =
        tokio::spawn(
            async move { open(&ada, new_ticket("Cannot sign in", &locked_out, None)).await },
        );
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the opening did not wait for Unlock"
    );
    let hiding = tokio::spawn({
        let agent = agent.clone();
        async move { hide(&agent, &account).await }
    });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the hiding did not wait for the opening"
    );
    holding.commit().await.unwrap();

    let (status, answer) = opening.await.unwrap();
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    hiding.await.unwrap();
    assert_eq!(
        tickets_of(&agent, brightfield).await,
        [answer["number"].as_i64().unwrap()]
    );
}

/// The e-mail each message the outbox delivers is addressed to, with its Message-ID.
pub(super) async fn deliver(db: &PgPool, client: &Client) -> Vec<(String, String)> {
    let transport = AsyncStubTransport::new_ok();
    let clock = client.state.session_limits.clock();
    crate::outbound::deliver_due(db, &transport, clock, None)
        .await
        .unwrap();
    transport
        .messages()
        .await
        .into_iter()
        .map(|(envelope, raw)| {
            let to: Vec<String> = envelope.to().iter().map(ToString::to_string).collect();
            let id = raw
                .lines()
                .find_map(|line| line.strip_prefix("Message-ID: "))
                .unwrap_or_else(|| panic!("no Message-ID: {raw}"))
                .to_owned();
            (to.join(","), id)
        })
        .collect()
}

/// Opening sends no e-mail, and the ticket skips the inbox. An agent's reply goes to the address
/// the requester signed in with, not the first she registered, until she writes on the ticket by
/// e-mail: then it goes where she wrote from.
#[sqlx::test]
async fn replies_go_to_the_address_signed_in_with_until_the_requester_writes_by_e_mail(db: PgPool) {
    let desk = desk(&db).await;
    let number = opened(&desk.ada, new_ticket("Cannot sign in", &desk.unlock, None)).await;
    assert_eq!(deliver(&db, &desk.agent).await, []);
    assert_eq!(desk.agent.get("/api/inbox").await, json!([]));

    let reply = |body: &str| json!({"body": body});
    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        reply("Try again now."),
        StatusCode::ACCEPTED,
    )
    .await;
    let sent = deliver(&db, &desk.agent).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, SIGNED_IN_WITH);

    // She answers the reply by e-mail from her first address.
    let raw = format!(
        "From: Ada Fenwright <ada@brightfield.test>\r\nTo: helpdesk@helpdesk.test\r\n\
         Message-ID: <answer-1@brightfield.test>\r\nIn-Reply-To: {}\r\n\
         Subject: Re: Cannot sign in\r\n\r\nStill locked.\r\n",
        sent[0].1
    );
    let mut tx = db.begin().await.unwrap();
    let incoming = crate::mail::Incoming::parse(raw.as_bytes()).unwrap();
    let routed = crate::mail::route(&mut tx, &crate::clock::Clock::system(), &incoming)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert!(
        matches!(routed, crate::mail::Routed::Reply { .. }),
        "{routed:?}"
    );

    agent_does(
        &desk.agent,
        "POST",
        &format!("/api/tickets/{number}/replies"),
        reply("Unlocked again."),
        StatusCode::ACCEPTED,
    )
    .await;
    let sent = deliver(&db, &desk.agent).await;
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0].0, "ada@brightfield.test");
}

/// Add-ons hear of the ticket as of one an e-mail opened: its first message is received, with the
/// ticket's number.
#[sqlx::test]
async fn add_ons_hear_of_the_message_received(db: PgPool) {
    let desk = desk(&db).await;
    let number = opened(&desk.ada, new_ticket("Cannot sign in", &desk.unlock, None)).await;
    let events: Vec<(String, Value)> =
        sqlx::query_as("SELECT kind, data FROM events ORDER BY created_at")
            .fetch_all(&db)
            .await
            .unwrap();
    let ticket = desk.agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(
        events,
        [(
            "message.received".to_owned(),
            json!({
                "message_id": ticket["timeline"][0]["id"],
                "ticket_number": number,
                "from_address": SIGNED_IN_WITH,
                "from_name": "Ada Fenwright",
                "subject": "Cannot sign in",
                "body_text": "The screen says the account is locked.",
                "automatic": false,
            })
        )]
    );
}

/// The portal offers requesters the topics they see that are not retired, as a tree with each
/// topic's names: never one hidden from them, under a hidden one, or retired.
#[sqlx::test]
async fn the_portal_offers_the_topics_requesters_see(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        desk.ada.get("/api/portal/topics").await,
        json!([{
            "id": desk.account,
            "names": {"en": "Account", "it": "Account"},
            "children": [{
                "id": desk.unlock,
                "names": {"en": "Unlock", "it": "Sblocco"},
                "children": [{
                    "id": desk.locked_out,
                    "names": {"en": "Locked out", "it": "Bloccato fuori"},
                    "children": [],
                }],
            }],
        }])
    );
}

/// The portal offers the requester the active assets they hold, by kind: not a retired one, nor a
/// colleague's.
#[sqlx::test]
async fn the_portal_offers_the_active_assets_the_requester_holds(db: PgPool) {
    let desk = desk(&db).await;
    assert_eq!(
        desk.ada.get("/api/portal/assets").await,
        json!([{"id": desk.ada_s_laptop, "name": "lap-ada", "kind": "Laptop"}])
    );
}
