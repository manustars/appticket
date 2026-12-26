//! Parent tickets within the customer access (ADR 0012): a parent of the help desk's own
//! organization, Northgate, tracks a mail outage with a child of Brightfield and one of Oakmont. An
//! agent limited to Brightfield sees on Brightfield's child the parent's number and title only,
//! without opening it; an agent limited to Brightfield and Northgate sees on the parent only
//! Brightfield's child, the announcements that reached Brightfield or Northgate with their
//! recipients there, and the messages of their requesters. On a child,
//! the announcements its customer's key requesters received are listed with their recipients only.
//! Sending an announcement and resolving the children need access to all customers, and so do
//! reading and writing internal notes on the parent.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, role_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// A number no ticket has.
const MISSING: i64 = 999_999;

/// The announcement sent once Oakmont's child is attached.
const DOWN: &str = "The mail is down; we are on it.";
/// The announcement sent once Brightfield's child is attached too.
const BACK: &str = "The mail is back.";

/// Northgate's parent ticket, "Mail is down", linking the hosted mail service, which Oakmont uses.
/// Northgate has Sara, Brightfield Ada and Oakmont Otto as key requesters, each with a child ticket
/// of their own customer but Sara. Oakmont's child was attached first, and an announcement sent;
/// then Brightfield's child, and a second announcement sent.
struct Outage {
    northgate: Uuid,
    oakmont: Uuid,
    /// Northgate's key requester.
    sara: Uuid,
    /// The role of every agent here: working on tickets and replying.
    support: Uuid,
    /// The hosted mail service.
    mail: Uuid,
    parent: i64,
    /// Brightfield's child, of Ada.
    ada_ticket: i64,
    /// Oakmont's child, of Otto.
    otto_ticket: i64,
    /// Limited to Brightfield.
    lena: Client,
    /// Limited to Brightfield and Northgate.
    hana: Client,
    /// With access to all customers.
    omar: Client,
}

async fn outage(db: &PgPool) -> Outage {
    let northgate = testing::help_desk(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let sara = testing::requester(db, northgate, "sara@northgate.test").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    for key in [sara, ada, otto] {
        crate::key_requesters::mark(db, key, None).await.unwrap();
    }
    let mail = crate::catalog::create_service(db, "Hosted mail", "")
        .await
        .unwrap();
    crate::catalog::use_service(db, mail, oakmont)
        .await
        .unwrap();
    let parent = testing::ticket(db, northgate, None, "<outage@northgate.test>").await;
    sqlx::query("UPDATE tickets SET title = 'Mail is down' WHERE number = $1")
        .bind(parent)
        .execute(db)
        .await
        .unwrap();
    crate::catalog::link_service(db, parent, mail, true)
        .await
        .unwrap();
    let ada_ticket = testing::ticket(db, brightfield, Some(ada), "<ada@brightfield.test>").await;
    let otto_ticket = testing::ticket(db, oakmont, Some(otto), "<otto@oakmont.test>").await;

    let support = role_with(db, "Support", &[Permission::WorkTickets, Permission::Reply]).await;
    let outage = Outage {
        northgate,
        oakmont,
        sara,
        support,
        mail,
        parent,
        ada_ticket,
        otto_ticket,
        lena: Client::with_access(
            db,
            "lena@northgate.test",
            support,
            &CustomerAccess::Only(vec![brightfield]),
        )
        .await,
        hana: Client::with_access(
            db,
            "hana@northgate.test",
            support,
            &CustomerAccess::Only(vec![brightfield, northgate]),
        )
        .await,
        omar: Client::with_role(db, "omar@northgate.test", support).await,
    };
    for (child, announcement) in [(otto_ticket, DOWN), (ada_ticket, BACK)] {
        let (status, json) = outage
            .omar
            .call(
                "PUT",
                &format!("/api/tickets/{child}/parent"),
                Some(json!({"parent_number": parent})),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        let (status, json) = outage
            .omar
            .call(
                "POST",
                &format!("/api/tickets/{parent}/announcements"),
                Some(json!({"body": announcement})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{json}");
    }
    outage
}

/// The ticket `number` as `agent` sees it.
async fn seen(agent: &Client, number: i64) -> Value {
    agent.get(&format!("/api/tickets/{number}")).await
}

/// A limited agent without access to Northgate sees on Brightfield's child the parent's number and
/// title only, neither its state nor its customer, and opening the parent is not found as a ticket
/// that does not exist. Agents with access to Northgate, through a list or all customers, see the
/// parent as before.
#[sqlx::test]
async fn a_child_shows_a_parent_outside_the_access_by_its_number_and_title_only(db: PgPool) {
    let o = outage(&db).await;
    assert_eq!(
        seen(&o.lena, o.ada_ticket).await["parent"],
        json!({"number": o.parent, "title": "Mail is down", "state": null, "customer_name": null})
    );
    assert_eq!(
        o.lena
            .call("GET", &format!("/api/tickets/{}", o.parent), None)
            .await,
        o.lena
            .call("GET", &format!("/api/tickets/{MISSING}"), None)
            .await
    );
    for agent in [&o.hana, &o.omar] {
        assert_eq!(
            seen(agent, o.ada_ticket).await["parent"],
            json!({"number": o.parent, "title": "Mail is down", "state": "open",
                   "customer_name": "Northgate"})
        );
    }
}

/// The announcements listed on a ticket's timeline as `agent` sees it: each one's body, with its
/// recipients by customer and address.
async fn announcements(agent: &Client, number: i64) -> Vec<(String, Vec<(String, String)>)> {
    seen(agent, number).await["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "announcement")
        .map(|a| {
            let recipients = a["recipients"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    (
                        r["customer_name"].as_str().unwrap().to_owned(),
                        r["address"].as_str().unwrap().to_owned(),
                    )
                })
                .collect();
            (a["body"].as_str().unwrap().to_owned(), recipients)
        })
        .collect()
}

/// The children listed on a ticket as `agent` sees it, by number.
async fn children(agent: &Client, number: i64) -> Vec<i64> {
    seen(agent, number).await["children"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["number"].as_i64().unwrap())
        .collect()
}

/// An announcement's body with its recipients by customer and address, as `announcements` lists it.
fn announced(body: &str, recipients: &[(&str, &str)]) -> (String, Vec<(String, String)>) {
    (
        body.to_owned(),
        recipients
            .iter()
            .map(|(customer, address)| ((*customer).to_owned(), (*address).to_owned()))
            .collect(),
    )
}

/// An agent limited to Brightfield and Northgate sees on the parent only Brightfield's child and,
/// on each announcement, only the recipients of Brightfield and Northgate: none of Oakmont, whether
/// reached through its child or through the service it uses. An agent with access to all
/// customers sees every child and every recipient, as before.
#[sqlx::test]
async fn a_parent_shows_only_the_children_and_recipients_within_the_access(db: PgPool) {
    let o = outage(&db).await;
    assert_eq!(children(&o.hana, o.parent).await, [o.ada_ticket]);
    assert_eq!(
        announcements(&o.hana, o.parent).await,
        [
            announced(DOWN, &[("Northgate", "sara@northgate.test")]),
            announced(
                BACK,
                &[
                    ("Brightfield", "ada@brightfield.test"),
                    ("Northgate", "sara@northgate.test")
                ]
            ),
        ]
    );
    let page = seen(&o.hana, o.parent).await.to_string();
    assert!(
        !page.contains("Oakmont") && !page.contains("otto@"),
        "{page}"
    );

    assert_eq!(
        children(&o.omar, o.parent).await,
        [o.ada_ticket, o.otto_ticket]
    );
    assert_eq!(
        announcements(&o.omar, o.parent).await,
        [
            announced(
                DOWN,
                &[
                    ("Northgate", "sara@northgate.test"),
                    ("Oakmont", "otto@oakmont.test")
                ]
            ),
            announced(
                BACK,
                &[
                    ("Brightfield", "ada@brightfield.test"),
                    ("Northgate", "sara@northgate.test"),
                    ("Oakmont", "otto@oakmont.test")
                ]
            ),
        ]
    );
}

/// On a child, the parent's announcements its customer's key requesters received are listed with
/// those recipients only, whoever looks: on Brightfield's child, the second announcement to Ada,
/// the first having been sent before Brightfield's child was attached; on Oakmont's child, both, to
/// Otto. Agents see there what their customer was told, and no other customer.
#[sqlx::test]
async fn a_child_shows_the_announcements_its_customer_received_with_its_recipients_only(
    db: PgPool,
) {
    let o = outage(&db).await;
    for agent in [&o.lena, &o.hana, &o.omar] {
        assert_eq!(
            announcements(agent, o.ada_ticket).await,
            [announced(BACK, &[("Brightfield", "ada@brightfield.test")])]
        );
    }
    let page = seen(&o.lena, o.ada_ticket).await.to_string();
    assert!(
        !page.contains("Northgate") && !page.contains("Oakmont"),
        "{page}"
    );
    assert_eq!(
        announcements(&o.omar, o.otto_ticket).await,
        [
            announced(DOWN, &[("Oakmont", "otto@oakmont.test")]),
            announced(BACK, &[("Oakmont", "otto@oakmont.test")]),
        ]
    );
}

/// A ticket of Northgate that sent an announcement through a service it links, then became a
/// child, lists its own announcement beside its parent's announcements that Northgate's key
/// requesters received, each saying whether it came from the parent. To a limited agent, all of
/// them show only the recipients of Northgate, the child's customer, also to Ines, who has access
/// to Oakmont too; an agent with access to all customers sees its own announcement as before, to
/// every recipient.
#[sqlx::test]
async fn a_child_that_announced_before_keeps_its_own_announcements(db: PgPool) {
    const SLOW: &str = "Backups are slow tonight.";
    let o = outage(&db).await;
    let backups = testing::ticket(&db, o.northgate, None, "<backups@northgate.test>").await;
    let on = |action: String| format!("/api/tickets/{backups}/{action}");
    for (method, uri, body) in [
        ("PUT", on(format!("services/{}", o.mail)), None),
        (
            "POST",
            on("announcements".into()),
            Some(json!({"body": SLOW})),
        ),
        (
            "PUT",
            on("parent".into()),
            Some(json!({"parent_number": o.parent})),
        ),
    ] {
        let (status, json) = o.omar.call(method, &uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {json}");
    }

    let sara = ("Northgate", "sara@northgate.test");
    assert_eq!(
        announcements(&o.omar, backups).await,
        [
            announced(DOWN, &[sara]),
            announced(BACK, &[sara]),
            announced(SLOW, &[sara, ("Oakmont", "otto@oakmont.test")]),
        ]
    );
    let ines = Client::with_access(
        &db,
        "ines@northgate.test",
        o.support,
        &CustomerAccess::Only(vec![o.northgate, o.oakmont]),
    )
    .await;
    for agent in [&o.hana, &ines] {
        assert_eq!(
            announcements(agent, backups).await,
            [
                announced(DOWN, &[sara]),
                announced(BACK, &[sara]),
                announced(SLOW, &[sara]),
            ]
        );
    }
    let from_parent: Vec<Value> = seen(&o.omar, backups).await["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "announcement")
        .map(|a| a["from_parent"].clone())
        .collect();
    assert_eq!(from_parent, [true, true, false]);
}

/// Sending an announcement from the parent and resolving its children are refused to an agent
/// limited to Brightfield and Northgate, who sees the parent and whose role allows both, since they
/// write to key requesters of customers outside the access; nothing is sent and no child changes.
/// An agent with access to all customers does both, as before.
#[sqlx::test]
async fn announcing_and_resolving_the_children_need_access_to_all_customers(db: PgPool) {
    let o = outage(&db).await;
    let views = async || {
        let mut views = Vec::new();
        for number in [o.parent, o.ada_ticket, o.otto_ticket] {
            views.push(seen(&o.omar, number).await);
        }
        views
    };
    let before = views().await;
    let announce = format!("/api/tickets/{}/announcements", o.parent);
    let resolve = format!("/api/tickets/{}/resolve-children", o.parent);
    let body = Some(json!({"body": "The mail works again."}));
    for (uri, what) in [
        (&announce, "send announcements from a parent ticket"),
        (&resolve, "resolve the children of a parent ticket"),
    ] {
        assert_eq!(
            o.hana.call("POST", uri, body.clone()).await,
            (
                StatusCode::FORBIDDEN,
                json!({"error": format!("Only an agent with access to all customers can {what}.")})
            ),
            "{uri}"
        );
    }
    assert_eq!(views().await, before, "nothing changed");

    let (status, json) = o.omar.call("POST", &announce, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let (status, json) = o.omar.call("POST", &resolve, body).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json["resolved"], 2, "{json}");
}

/// On a parent, a limited agent sees only the announcements that reached one of their customers:
/// once Sara is no longer a key requester, an announcement goes to Ada and Otto only, and Gina,
/// limited to Northgate, does not see it, while Hana, with access to Brightfield too, sees it with
/// Ada, and an agent with access to all customers sees every announcement.
#[sqlx::test]
async fn a_parent_lists_to_a_limited_agent_only_the_announcements_that_reached_their_customers(
    db: PgPool,
) {
    const TOMORROW: &str = "Mailboxes are moved tomorrow night.";
    let o = outage(&db).await;
    crate::key_requesters::unmark(&db, o.sara).await.unwrap();
    let (status, json) = o
        .omar
        .call(
            "POST",
            &format!("/api/tickets/{}/announcements", o.parent),
            Some(json!({"body": TOMORROW})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let gina = Client::with_access(
        &db,
        "gina@northgate.test",
        o.support,
        &CustomerAccess::Only(vec![o.northgate]),
    )
    .await;

    let sara = ("Northgate", "sara@northgate.test");
    let ada = ("Brightfield", "ada@brightfield.test");
    let otto = ("Oakmont", "otto@oakmont.test");
    assert_eq!(
        announcements(&gina, o.parent).await,
        [announced(DOWN, &[sara]), announced(BACK, &[sara])]
    );
    let page = seen(&gina, o.parent).await.to_string();
    assert!(!page.contains("tomorrow"), "{page}");
    assert_eq!(
        announcements(&o.hana, o.parent).await,
        [
            announced(DOWN, &[sara]),
            announced(BACK, &[ada, sara]),
            announced(TOMORROW, &[ada]),
        ]
    );
    assert_eq!(
        announcements(&o.omar, o.parent).await,
        [
            announced(DOWN, &[sara, otto]),
            announced(BACK, &[ada, sara, otto]),
            announced(TOMORROW, &[ada, otto]),
        ]
    );
}

/// The senders of the messages received on a ticket as `agent` sees it, by address.
async fn received_from(agent: &Client, number: i64) -> Vec<String> {
    let mut senders: Vec<String> = seen(agent, number).await["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "message" && entry["direction"] == "inbound")
        .map(|m| m["from_address"].as_str().unwrap().to_owned())
        .collect();
    senders.sort();
    senders
}

/// Answers to an announcement come back to the parent. A limited agent sees there only the
/// messages of requesters of their customers: Hana sees Sara's answer, of Northgate, but neither
/// Otto's, of Oakmont, nor those of senders who are nobody's requester, such as the message that
/// opened the parent, since a sender is never guessed. On other tickets nothing changes: Hana
/// still sees the message that opened Brightfield's child. An agent with access to all customers
/// sees every message, as before. So in the parent's history: that a message reopened it is there
/// for Hana, and which one only when she sees it.
#[sqlx::test]
async fn on_a_parent_a_limited_agent_sees_only_the_messages_of_their_customers_requesters(
    db: PgPool,
) {
    let o = outage(&db).await;
    for (from, to) in [
        ("otto@oakmont.test", "otto@oakmont.test"),
        ("sara@northgate.test", "sara@northgate.test"),
        ("eve@elsewhere.test", "sara@northgate.test"),
    ] {
        let announced: String = sqlx::query_scalar(
            "SELECT rfc_message_id FROM messages WHERE to_address = $1 ORDER BY created_at LIMIT 1",
        )
        .bind(to)
        .fetch_one(&db)
        .await
        .unwrap();
        let answer = crate::mail::Incoming {
            rfc_message_id: Some(format!("<answer.{from}>")),
            in_reply_to: vec![announced],
            references: Vec::new(),
            from_address: from.into(),
            from_name: None,
            subject: format!("Re: Mail is down [#{}]", o.parent),
            body_text: "Here too.".into(),
            automatic: false,
            raw: Vec::new(),
        };
        o.omar.moves(o.parent, "waiting").await;
        let mut tx = db.begin().await.unwrap();
        crate::mail::route(&mut tx, &crate::clock::Clock::system(), &answer)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    let reopened_by = async |agent: &Client| -> Vec<Value> {
        let uri = format!("/api/tickets/{}/history", o.parent);
        let changes = agent.get(&uri).await;
        let changes = changes.as_array().unwrap().iter();
        changes
            .filter(|c| c["made_by"]["kind"] == "message")
            .map(|c| c["made_by"]["message_id"].clone())
            .collect()
    };
    // Newest first: Eve's, Sara's and Otto's.
    let all = reopened_by(&o.omar).await;
    assert!(all.len() == 3 && !all.contains(&Value::Null), "{all:?}");
    assert_eq!(
        reopened_by(&o.hana).await,
        [Value::Null, all[1].clone(), Value::Null]
    );
    assert_eq!(
        received_from(&o.omar, o.parent).await,
        [
            "eve@elsewhere.test",
            "otto@oakmont.test",
            "sara@northgate.test",
            "someone@brightfield.test"
        ]
    );
    assert_eq!(
        received_from(&o.hana, o.parent).await,
        ["sara@northgate.test"]
    );
    let page = seen(&o.hana, o.parent).await.to_string();
    assert!(!page.contains("oakmont"), "{page}");
    assert_eq!(
        received_from(&o.hana, o.ada_ticket).await,
        ["someone@brightfield.test"]
    );
}

/// The internal notes on a ticket's timeline as `agent` sees it, by body.
async fn notes(agent: &Client, number: i64) -> Vec<String> {
    seen(agent, number).await["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["kind"] == "note")
        .map(|n| n["body"].as_str().unwrap().to_owned())
        .collect()
}

/// Internal notes on a parent are about every customer the failure affects and belong to none of
/// them. Hana, limited to Brightfield and Northgate, sees none on the parent and is refused writing
/// one, though her role allows it; Lena, limited to Brightfield, is told the parent does not exist,
/// as before. An agent with access to all customers writes and reads them as before. On a ticket of
/// Northgate that is no parent, Hana writes and reads notes as before.
#[sqlx::test]
async fn internal_notes_on_a_parent_need_access_to_all_customers(db: PgPool) {
    const OLD: &str = "Oakmont's mailboxes are still on the old server.";
    const FIXED: &str = "Restarted the mail queue.";
    let o = outage(&db).await;
    let on = |number: i64| format!("/api/tickets/{number}/notes");
    let (status, json) = o
        .omar
        .call("POST", &on(o.parent), Some(json!({"body": OLD})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(notes(&o.omar, o.parent).await, [OLD]);
    assert!(notes(&o.hana, o.parent).await.is_empty());
    let page = seen(&o.hana, o.parent).await.to_string();
    assert!(!page.contains("old server"), "{page}");
    assert_eq!(seen(&o.hana, o.parent).await["is_parent"], true);

    assert_eq!(
        o.hana
            .call("POST", &on(o.parent), Some(json!({"body": FIXED})))
            .await,
        (
            StatusCode::FORBIDDEN,
            json!({"error": "Only an agent with access to all customers can write internal notes on a parent ticket."})
        )
    );
    assert_eq!(
        o.lena
            .call("POST", &on(o.parent), Some(json!({"body": FIXED})))
            .await,
        o.lena
            .call("POST", &on(MISSING), Some(json!({"body": FIXED})))
            .await
    );
    assert_eq!(notes(&o.omar, o.parent).await, [OLD], "nothing written");

    let plain = testing::ticket(&db, o.northgate, Some(o.sara), "<plain@northgate.test>").await;
    let (status, json) = o
        .hana
        .call("POST", &on(plain), Some(json!({"body": FIXED})))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    assert_eq!(notes(&o.hana, plain).await, [FIXED]);
    assert_eq!(seen(&o.hana, plain).await["is_parent"], false);
}
