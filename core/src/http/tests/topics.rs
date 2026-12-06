//! The list of topics (ADR 0016, docs/domain-rules.md "Topics"): one tree of at most three levels
//! for every customer, each topic named in English and Italian, kept by agents who manage topics
//! and have access to all customers.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// Adds a topic named `en` and `it` under `parent`, or at the top; its id.
async fn add(api: &Client, parent: Option<&str>, en: &str, it: &str) -> String {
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

/// An agent who manages topics adds them at the top and under another, and reads them back as a
/// tree: each with its names and its path in both languages, seen by requesters and not retired.
#[sqlx::test]
async fn topics_are_added_at_the_top_and_under_another(db: PgPool) {
    let admin = Client::new(&db).await;

    let account = add(&admin, None, "Account", "Account").await;
    let unlock = add(&admin, Some(&account), "Unlock", "Sblocco").await;
    let mail = add(&admin, None, "Mail", "Posta").await;

    assert_eq!(
        admin.get("/api/topics").await,
        json!([
            {
                "id": account,
                "parent_id": null,
                "names": {"en": "Account", "it": "Account"},
                "path": {"en": "Account", "it": "Account"},
                "seen_by_requesters": true,
                "requesters_see": true,
                "retired_at": null,
                "children": [{
                    "id": unlock,
                    "parent_id": account,
                    "names": {"en": "Unlock", "it": "Sblocco"},
                    "path": {"en": "Account › Unlock", "it": "Account › Sblocco"},
                    "seen_by_requesters": true,
                    "requesters_see": true,
                    "retired_at": null,
                    "children": [],
                }],
            },
            {
                "id": mail,
                "parent_id": null,
                "names": {"en": "Mail", "it": "Posta"},
                "path": {"en": "Mail", "it": "Posta"},
                "seen_by_requesters": true,
                "requesters_see": true,
                "retired_at": null,
                "children": [],
            },
        ])
    );
}

/// What a refused call answers: its status and its sentence.
async fn refused(api: &Client, method: &str, uri: &str, body: Value) -> (StatusCode, String) {
    let (status, json) = api.call(method, uri, Some(body)).await;
    (
        status,
        json["error"].as_str().unwrap_or_default().to_owned(),
    )
}

/// Every topic as `path in English / path in Italian`, in the order of the tree.
async fn paths(api: &Client) -> Vec<String> {
    fn walk(topics: &Value, into: &mut Vec<String>) {
        for topic in topics.as_array().unwrap() {
            into.push(format!(
                "{} / {}",
                topic["path"]["en"].as_str().unwrap(),
                topic["path"]["it"].as_str().unwrap()
            ));
            walk(&topic["children"], into);
        }
    }
    let mut into = Vec::new();
    walk(&api.get("/api/topics").await, &mut into);
    into
}

/// A topic is renamed in either language: the names given replace its own, and the topics under
/// it are read under its new name.
#[sqlx::test]
async fn a_topic_is_renamed_in_either_language(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = add(&admin, None, "Account", "Account").await;
    add(&admin, Some(&account), "Unlock", "Sblocca").await;

    for (names, expected) in [
        (
            json!({"en": "Account", "it": " Utenza "}),
            ["Account / Utenza", "Account › Unlock / Utenza › Sblocca"],
        ),
        (
            json!({"en": "Accounts", "it": "Utenza"}),
            ["Accounts / Utenza", "Accounts › Unlock / Utenza › Sblocca"],
        ),
    ] {
        let (status, json) = admin
            .call(
                "PUT",
                &format!("/api/topics/{account}/names"),
                Some(json!({"names": names})),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(paths(&admin).await, expected);
    }

    assert_eq!(
        refused(
            &admin,
            "PUT",
            &format!("/api/topics/{}/names", Uuid::new_v4()),
            json!({"names": {"en": "Mail", "it": "Posta"}}),
        )
        .await,
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );
}

/// The list goes three levels deep and no deeper: a topic under one on the third level is refused
/// with a sentence naming where, and nothing is added. A parent that does not exist is not found.
#[sqlx::test]
async fn the_list_is_at_most_three_levels_deep(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let office = add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;

    let licence =
        |parent: String| json!({"parent_id": parent, "names": {"en": "Licence", "it": "Licenza"}});
    assert_eq!(
        refused(&admin, "POST", "/api/topics", licence(office)).await,
        (
            StatusCode::CONFLICT,
            "Topics go at most three levels deep, and Software › Installation › Office suite is \
             on the third: add the topic beside it or higher up."
                .to_owned()
        )
    );
    assert_eq!(
        refused(
            &admin,
            "POST",
            "/api/topics",
            licence(Uuid::new_v4().to_string())
        )
        .await,
        (StatusCode::NOT_FOUND, "Parent topic not found.".to_owned())
    );
    assert_eq!(
        paths(&admin).await,
        [
            "Software / Software",
            "Software › Installation / Software › Installazione",
            "Software › Installation › Office suite / Software › Installazione › Suite per ufficio",
        ]
    );
}

/// Topics under the same parent, or at the top, have different names in each language, ignoring
/// case: a taken name is refused in the language it is taken in, while the same name under
/// another parent, or the parent's own, is not.
#[sqlx::test]
async fn names_are_unique_among_siblings_in_each_language(db: PgPool) {
    let admin = Client::new(&db).await;
    let account = add(&admin, None, "Account", "Account").await;
    let software = add(&admin, None, "Software", "Software").await;
    let problem = add(&admin, Some(&software), "Problem", "Problema").await;
    add(&admin, Some(&software), "Installation", "Installazione").await;

    let new = |parent: Option<&str>, en: &str, it: &str| json!({"parent_id": parent, "names": {"en": en, "it": it}});
    for (body, why) in [
        (
            new(None, "ACCOUNT", "Utenza"),
            "Another topic at the top of the list is already called Account in English.",
        ),
        (
            new(None, "Accounts", "account "),
            "Another topic at the top of the list is already called Account in Italian.",
        ),
        (
            new(Some(&software), "problem", "Guasto"),
            "Another topic under Software is already called Problem in English.",
        ),
    ] {
        assert_eq!(
            refused(&admin, "POST", "/api/topics", body.clone()).await,
            (StatusCode::CONFLICT, why.to_owned()),
            "{body}"
        );
    }
    assert_eq!(
        refused(
            &admin,
            "PUT",
            &format!("/api/topics/{problem}/names"),
            json!({"names": {"en": "Fault", "it": "INSTALLAZIONE"}}),
        )
        .await,
        (
            StatusCode::CONFLICT,
            "Another topic under Software is already called Installazione in Italian.".to_owned()
        )
    );

    add(&admin, Some(&account), "Problem", "Problema").await;
    add(&admin, Some(&account), "Account", "Account").await;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/topics/{problem}/names"),
            Some(json!({"names": {"en": "PROBLEM", "it": "problema"}})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "a topic keeps its own name in another case: {json}"
    );
    assert_eq!(
        paths(&admin).await,
        [
            "Account / Account",
            "Account › Account / Account › Account",
            "Account › Problem / Account › Problema",
            "Software / Software",
            "Software › Installation / Software › Installazione",
            "Software › PROBLEM / Software › problema",
        ]
    );
}

/// A topic is named in English and in Italian, both required, and in no other language, each
/// name on one line and not too long; the sentence says what to fix.
#[sqlx::test]
async fn a_topic_is_named_in_english_and_italian(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = add(&admin, None, "Mail", "Posta").await;

    let long = "x".repeat(101);
    for (names, why) in [
        (
            json!({"en": "Printing"}),
            "A topic needs a name in Italian.",
        ),
        (
            json!({"en": " ", "it": "Stampa"}),
            "A topic needs a name in English.",
        ),
        (
            json!({"en": "Printing", "it": "Stampa", "de": "Drucken"}),
            "\"de\" is not a language of the product: a topic is named in English and Italian.",
        ),
        (
            json!({"en": "Printing", "it": "Stampa\nlaser"}),
            "The name in Italian holds a line break or another control character.",
        ),
        // Line breaks that are not control characters: the line and paragraph separators.
        (
            json!({"en": "Printing\u{2028}laser", "it": "Stampa"}),
            "The name in English holds a line break or another control character.",
        ),
        (
            json!({"en": "Printing", "it": "Stampa\u{2029}laser"}),
            "The name in Italian holds a line break or another control character.",
        ),
        (
            json!({"en": "Printing\u{85}laser", "it": "Stampa"}),
            "The name in English holds a line break or another control character.",
        ),
        (
            json!({"en": long, "it": "Stampa"}),
            "The name in English is longer than 100 characters.",
        ),
    ] {
        for (method, uri) in [
            ("POST", "/api/topics".to_owned()),
            ("PUT", format!("/api/topics/{mail}/names")),
        ] {
            assert_eq!(
                refused(&admin, method, &uri, json!({"names": names})).await,
                (StatusCode::CONFLICT, why.to_owned()),
                "{method} {uri} {names}"
            );
        }
    }
    add(&admin, None, &"x".repeat(100), "Stampa").await;
    assert_eq!(
        paths(&admin).await,
        [
            "Mail / Posta".to_owned(),
            format!("{0} / Stampa", "x".repeat(100)),
        ]
    );
}

/// Every change of the list, made on the topic `topic` with `other` as a parent: adding under it,
/// renaming, moving, hiding from requesters, retiring and bringing back, in an order that a role
/// allowed to manage topics carries out one after the other.
fn changes(topic: &str, other: &str) -> Vec<(&'static str, String, Option<Value>)> {
    vec![
        (
            "POST",
            "/api/topics".to_owned(),
            Some(json!({"parent_id": other, "names": {"en": "Printing", "it": "Stampa"}})),
        ),
        (
            "PUT",
            format!("/api/topics/{topic}/names"),
            Some(json!({"names": {"en": "E-mail", "it": "Posta elettronica"}})),
        ),
        (
            "PUT",
            format!("/api/topics/{topic}/parent"),
            Some(json!({"parent_id": other})),
        ),
        (
            "PUT",
            format!("/api/topics/{topic}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": false})),
        ),
        ("POST", format!("/api/topics/{topic}/retire"), None),
        ("POST", format!("/api/topics/{topic}/bring-back"), None),
    ]
}

/// Managing topics is a permission roles are given like any other: an agent whose role lacks it
/// reads the list but changes nothing in it, and one whose role holds it makes every change.
#[sqlx::test]
async fn managing_topics_needs_its_permission(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = add(&admin, None, "Mail", "Posta").await;
    let office = add(&admin, None, "Office", "Ufficio").await;
    let catalog = agent_with(
        &db,
        "carla@northgate.test",
        &[Permission::ManageCatalog],
        &CustomerAccess::All,
    )
    .await;
    let keeper = agent_with(
        &db,
        "tomas@northgate.test",
        &[Permission::ManageTopics],
        &CustomerAccess::All,
    )
    .await;

    let before = catalog.get("/api/topics").await;

    for (method, uri, body) in changes(&mail, &office) {
        let (status, json) = catalog.call(method, &uri, body).await;
        assert_eq!(
            (status, &json["error"]),
            (
                StatusCode::FORBIDDEN,
                &json!("Your role does not allow managing topics.")
            ),
            "{method} {uri}"
        );
    }
    assert_eq!(catalog.get("/api/topics").await, before);

    for (method, uri, body) in changes(&mail, &office) {
        let (status, json) = keeper.call(method, &uri, body).await;
        assert!(status.is_success(), "{method} {uri}: {status} {json}");
    }
    assert_eq!(
        paths(&catalog).await,
        [
            "Office / Ufficio",
            "Office › E-mail / Ufficio › Posta elettronica",
            "Office › Printing / Ufficio › Stampa",
        ]
    );
}

/// The list belongs to the whole help desk: an agent limited to some customers is refused every
/// change of it whatever their role allows, even before the topic is looked for, and still reads
/// the list, which says nothing of any customer, as tickets carry its topics.
#[sqlx::test]
async fn a_limited_agent_reads_the_list_but_does_not_change_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mail = add(&admin, None, "Mail", "Posta").await;
    let office = add(&admin, None, "Office", "Ufficio").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;
    let before = lena.get("/api/topics").await;

    for topic in [mail, Uuid::new_v4().to_string()] {
        for (method, uri, body) in changes(&topic, &office) {
            let (status, json) = lena.call(method, &uri, body).await;
            assert_eq!(
                (status, &json["error"]),
                (
                    StatusCode::FORBIDDEN,
                    &json!("Only an agent with access to all customers can manage topics.")
                ),
                "{method} {uri}"
            );
        }
    }
    assert_eq!(lena.get("/api/topics").await, before);
}

/// Puts the topic `id` under `parent`, or at the top; the status and the answer.
async fn move_to(api: &Client, id: &str, parent: Option<&str>) -> (StatusCode, Value) {
    api.call(
        "PUT",
        &format!("/api/topics/{id}/parent"),
        Some(json!({"parent_id": parent})),
    )
    .await
}

/// A topic moves under another parent or to the top, with the topics under it, and keeps its
/// tickets, which read it at its new place; moving it where it is changes nothing.
#[sqlx::test]
async fn a_topic_moves_under_another_or_to_the_top(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let hardware = add(&admin, None, "Hardware", "Hardware").await;
    let printers = add(&admin, Some(&software), "Printers", "Stampanti").await;
    add(&admin, Some(&printers), "Jam", "Inceppamento").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/tickets/{number}/topic"),
            Some(json!({"topic_id": printers})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let under_hardware = [
        "Hardware / Hardware",
        "Hardware › Printers / Hardware › Stampanti",
        "Hardware › Printers › Jam / Hardware › Stampanti › Inceppamento",
        "Software / Software",
    ];
    for (parent, expected) in [
        (Some(&hardware), under_hardware),
        (Some(&hardware), under_hardware),
        (
            None,
            [
                "Hardware / Hardware",
                "Printers / Stampanti",
                "Printers › Jam / Stampanti › Inceppamento",
                "Software / Software",
            ],
        ),
    ] {
        let (status, json) = move_to(&admin, &printers, parent.map(String::as_str)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(paths(&admin).await, expected);
    }
    assert_eq!(
        admin.get(&format!("/api/tickets/{number}")).await["topic"]["path"],
        json!({"en": "Printers", "it": "Stampanti"})
    );
}

/// A move that would take the topic, or the topics under it, deeper than three levels is refused
/// with a sentence naming where, as is one that would put a topic under itself or under a topic
/// under it, and one under a topic that does not exist; a topic that does not exist is not found,
/// and a name taken under the new parent is refused in its language. None of them moves anything.
#[sqlx::test]
async fn a_move_stays_within_three_levels_and_out_of_the_topic_itself(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let office = add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    let hardware = add(&admin, None, "Hardware", "Hardware").await;
    let failure = add(&admin, Some(&hardware), "Failure", "Guasto").await;
    let disk = add(&admin, Some(&failure), "Disk", "Disco").await;
    let mail = add(&admin, None, "Mail", "Posta").await;
    add(&admin, Some(&hardware), "Problem", "Problema").await;
    let problem = add(&admin, Some(&software), "Problem", "Malfunzionamento").await;
    add(&admin, Some(&software), "Fault", "Guasto").await;
    let before = paths(&admin).await;

    let unknown = Uuid::new_v4().to_string();
    let deeper = |topic: &str, under: &str| {
        format!(
            "Topics go at most three levels deep, and the topics under {topic} would go deeper \
             under {under}: move it higher up."
        )
    };
    let itself = "A topic goes neither under itself nor under a topic under it: choose a place \
                  outside it."
        .to_owned();
    for (id, parent, expected) in [
        (
            &mail,
            &disk,
            (
                StatusCode::CONFLICT,
                "Topics go at most three levels deep, and Hardware › Failure › Disk is on the \
                 third: move the topic beside it or higher up."
                    .to_owned(),
            ),
        ),
        (
            &software,
            &hardware,
            (StatusCode::CONFLICT, deeper("Software", "Hardware")),
        ),
        (
            &installation,
            &failure,
            (
                StatusCode::CONFLICT,
                deeper("Software › Installation", "Hardware › Failure"),
            ),
        ),
        (&software, &software, (StatusCode::CONFLICT, itself.clone())),
        (&mail, &mail, (StatusCode::CONFLICT, itself.clone())),
        (&software, &office, (StatusCode::CONFLICT, itself.clone())),
        (&hardware, &failure, (StatusCode::CONFLICT, itself.clone())),
        (
            &problem,
            &hardware,
            (
                StatusCode::CONFLICT,
                "Another topic under Hardware is already called Problem in English.".to_owned(),
            ),
        ),
        (
            &failure,
            &software,
            (
                StatusCode::CONFLICT,
                "Another topic under Software is already called Guasto in Italian.".to_owned(),
            ),
        ),
        (
            &mail,
            &unknown,
            (StatusCode::NOT_FOUND, "Parent topic not found.".to_owned()),
        ),
        // Two levels under it: the database counts the levels before it looks for the parent.
        (
            &software,
            &unknown,
            (StatusCode::NOT_FOUND, "Parent topic not found.".to_owned()),
        ),
        (
            &unknown,
            &hardware,
            (StatusCode::NOT_FOUND, "Topic not found.".to_owned()),
        ),
    ] {
        assert_eq!(
            refused(
                &admin,
                "PUT",
                &format!("/api/topics/{id}/parent"),
                json!({"parent_id": parent})
            )
            .await,
            expected,
            "{id} under {parent}"
        );
    }
    // A body that forgets where the topic goes does not put it at the top.
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/topics/{installation}/parent"),
            Some(json!({})),
        )
        .await;
    assert!(status.is_client_error(), "{status} {json}");
    assert_eq!(paths(&admin).await, before);

    let (status, json) = move_to(&admin, &office, Some(&failure)).await;
    assert_eq!(
        status,
        StatusCode::NO_CONTENT,
        "a topic on the third level goes under one on the second: {json}"
    );
}

/// Every topic as `English path: own mark / what requesters get`, in the order of the tree.
async fn marks(api: &Client) -> Vec<String> {
    fn walk(topics: &Value, into: &mut Vec<String>) {
        for topic in topics.as_array().unwrap() {
            let seen = |field: &str| match topic[field].as_bool().unwrap() {
                true => "seen",
                false => "hidden",
            };
            into.push(format!(
                "{}: {} / {}",
                topic["path"]["en"].as_str().unwrap(),
                seen("seen_by_requesters"),
                seen("requesters_see")
            ));
            walk(&topic["children"], into);
        }
    }
    let mut into = Vec::new();
    walk(&api.get("/api/topics").await, &mut into);
    into
}

/// Marks the topic `id` as seen by requesters or not.
async fn mark(api: &Client, id: &str, seen: bool) {
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/topics/{id}/seen-by-requesters"),
            Some(json!({"seen_by_requesters": seen})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
}

/// A topic is marked as seen by requesters or not. One hidden from requesters hides the topics
/// under it, whatever their own mark, which the list keeps and which counts again once the topic
/// above is seen; marking a topic as it already is changes nothing, and a topic that does not exist
/// is not found.
#[sqlx::test]
async fn a_topic_hidden_from_requesters_hides_the_topics_under_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let network = add(&admin, None, "Network", "Rete").await;
    let firewall = add(
        &admin,
        Some(&network),
        "Firewall rule",
        "Regola del firewall",
    )
    .await;
    let vpn = add(&admin, Some(&network), "VPN", "VPN").await;
    add(&admin, Some(&vpn), "Access", "Accesso").await;
    add(&admin, None, "Mail", "Posta").await;

    mark(&admin, &firewall, false).await;
    assert_eq!(
        marks(&admin).await,
        [
            "Mail: seen / seen",
            "Network: seen / seen",
            "Network › Firewall rule: hidden / hidden",
            "Network › VPN: seen / seen",
            "Network › VPN › Access: seen / seen",
        ]
    );

    for _ in 0..2 {
        mark(&admin, &network, false).await;
        assert_eq!(
            marks(&admin).await,
            [
                "Mail: seen / seen",
                "Network: hidden / hidden",
                "Network › Firewall rule: hidden / hidden",
                "Network › VPN: seen / hidden",
                "Network › VPN › Access: seen / hidden",
            ]
        );
    }

    mark(&admin, &network, true).await;
    assert_eq!(
        marks(&admin).await,
        [
            "Mail: seen / seen",
            "Network: seen / seen",
            "Network › Firewall rule: hidden / hidden",
            "Network › VPN: seen / seen",
            "Network › VPN › Access: seen / seen",
        ]
    );

    assert_eq!(
        refused(
            &admin,
            "PUT",
            &format!("/api/topics/{}/seen-by-requesters", Uuid::new_v4()),
            json!({"seen_by_requesters": false}),
        )
        .await,
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );
}

/// Every topic as `English path` with ` (retired)` after a retired one, in the order of the tree.
async fn retirement(api: &Client) -> Vec<String> {
    fn walk(topics: &Value, into: &mut Vec<String>) {
        for topic in topics.as_array().unwrap() {
            let path = topic["path"]["en"].as_str().unwrap();
            into.push(match topic["retired_at"].is_string() {
                true => format!("{path} (retired)"),
                false => path.to_owned(),
            });
            walk(&topic["children"], into);
        }
    }
    let mut into = Vec::new();
    walk(&api.get("/api/topics").await, &mut into);
    into
}

/// Calls `action` (retire, bring-back) on the topic `id`; the status and the answer.
async fn on_topic(api: &Client, id: &str, action: &str) -> (StatusCode, Value) {
    api.call("POST", &format!("/api/topics/{id}/{action}"), None)
        .await
}

/// Retiring a topic retires the topics under it at every level, at the same time, and deletes
/// none: the list still gives them, and a ticket keeps the topic retired with the one above it.
/// Retiring a retired topic, one retired with the topic above it included, is refused, and a topic
/// that does not exist is not found.
#[sqlx::test]
async fn retiring_a_topic_retires_the_topics_under_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let office = add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    add(&admin, Some(&software), "Problem", "Problema").await;
    add(&admin, None, "Mail", "Posta").await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/tickets/{number}/topic"),
            Some(json!({"topic_id": installation})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let (status, json) = on_topic(&admin, &software, "retire").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        retirement(&admin).await,
        [
            "Mail",
            "Software (retired)",
            "Software › Installation (retired)",
            "Software › Installation › Office suite (retired)",
            "Software › Problem (retired)",
        ]
    );
    let list = admin.get("/api/topics").await;
    let when = &list[1]["retired_at"];
    assert_eq!(list[1]["children"][0]["retired_at"], *when, "{list}");
    assert_eq!(
        list[1]["children"][0]["children"][0]["retired_at"], *when,
        "{list}"
    );
    let kept = admin.get(&format!("/api/tickets/{number}")).await["topic"].clone();
    assert_eq!(kept["id"], installation.as_str());
    assert_eq!(kept["retired_at"], *when, "{kept}");

    for id in [&software, &office] {
        assert_eq!(
            refused(
                &admin,
                "POST",
                &format!("/api/topics/{id}/retire"),
                Value::Null
            )
            .await,
            (
                StatusCode::CONFLICT,
                "The topic is already retired.".to_owned()
            )
        );
    }
    assert_eq!(
        refused(
            &admin,
            "POST",
            &format!("/api/topics/{}/retire", Uuid::new_v4()),
            Value::Null
        )
        .await,
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );
    assert_eq!(admin.get("/api/topics").await, list);
}

/// A retired topic is brought back where it was, at the top or under a topic that is not retired,
/// and the topics under it stay retired, each brought back on its own; bringing back a topic that
/// is not retired is refused, and one that does not exist is not found.
#[sqlx::test]
async fn bringing_a_topic_back_does_not_bring_back_the_topics_under_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    add(&admin, Some(&software), "Problem", "Problema").await;
    let (status, json) = on_topic(&admin, &software, "retire").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    for (id, expected) in [
        (
            &software,
            [
                "Software",
                "Software › Installation (retired)",
                "Software › Installation › Office suite (retired)",
                "Software › Problem (retired)",
            ],
        ),
        (
            &installation,
            [
                "Software",
                "Software › Installation",
                "Software › Installation › Office suite (retired)",
                "Software › Problem (retired)",
            ],
        ),
    ] {
        let (status, json) = on_topic(&admin, id, "bring-back").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(retirement(&admin).await, expected);
    }

    assert_eq!(
        refused(
            &admin,
            "POST",
            &format!("/api/topics/{software}/bring-back"),
            Value::Null
        )
        .await,
        (StatusCode::CONFLICT, "The topic is not retired.".to_owned())
    );
    assert_eq!(
        refused(
            &admin,
            "POST",
            &format!("/api/topics/{}/bring-back", Uuid::new_v4()),
            Value::Null
        )
        .await,
        (StatusCode::NOT_FOUND, "Topic not found.".to_owned())
    );
}

/// No topic that is not retired ever sits under a retired one: adding a topic under a retired one,
/// putting one there and bringing one back under it are refused with a sentence naming it. A
/// retired topic keeps its name, which another topic beside it does not take. None of them changes
/// the list.
#[sqlx::test]
async fn no_topic_that_is_not_retired_goes_under_a_retired_one(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let mail = add(&admin, None, "Mail", "Posta").await;
    let (status, json) = on_topic(&admin, &software, "retire").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let before = admin.get("/api/topics").await;

    let under_retired =
        "The topic Software is retired: a topic goes only under one that is not retired.";
    for (method, uri, body, why) in [
        (
            "POST",
            "/api/topics".to_owned(),
            json!({"parent_id": software, "names": {"en": "Licence", "it": "Licenza"}}),
            under_retired,
        ),
        (
            "PUT",
            format!("/api/topics/{mail}/parent"),
            json!({"parent_id": software}),
            under_retired,
        ),
        (
            "POST",
            format!("/api/topics/{installation}/bring-back"),
            Value::Null,
            "The topic above it, Software, is retired: bring that one back first, or move the \
             topic under one that is not retired.",
        ),
        (
            "POST",
            "/api/topics".to_owned(),
            json!({"names": {"en": "software", "it": "Programmi"}}),
            "A retired topic at the top of the list is already called Software in English: \
             bring it back, or rename it.",
        ),
    ] {
        assert_eq!(
            refused(&admin, method, &uri, body).await,
            (StatusCode::CONFLICT, why.to_owned()),
            "{method} {uri}"
        );
    }
    assert_eq!(admin.get("/api/topics").await, before);
}

/// A topic put under a retired topic under it is told to choose a place outside it, as under any
/// topic under it, rather than that the topic is retired: a place outside it is what the agent
/// needs, retired or not. The list does not change.
#[sqlx::test]
async fn a_topic_under_a_retired_topic_under_it_is_told_to_choose_a_place_outside_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let office = add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    let hardware = add(&admin, None, "Hardware", "Hardware").await;
    let failure = add(&admin, Some(&hardware), "Failure", "Guasto").await;
    for retired in [&office, &failure] {
        let (status, json) = on_topic(&admin, retired, "retire").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    let before = admin.get("/api/topics").await;

    for (id, parent) in [(&hardware, &failure), (&software, &office)] {
        assert_eq!(
            refused(
                &admin,
                "PUT",
                &format!("/api/topics/{id}/parent"),
                json!({"parent_id": parent})
            )
            .await,
            (
                StatusCode::CONFLICT,
                "A topic goes neither under itself nor under a topic under it: choose a place \
                 outside it."
                    .to_owned()
            ),
            "{id} under {parent}"
        );
    }
    assert_eq!(admin.get("/api/topics").await, before);
}

/// A retired topic moves like any other and stays retired, under a topic that is not retired, at
/// the top or under a retired one: a topic retired with the one above it is brought back once
/// moved out from under it, and the topic above stays retired.
#[sqlx::test]
async fn a_retired_topic_moves_and_stays_retired(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let licences = add(&admin, Some(&software), "Licences", "Licenze").await;
    let hardware = add(&admin, None, "Hardware", "Hardware").await;
    let (status, json) = on_topic(&admin, &software, "retire").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    for (id, parent, expected) in [
        (
            &installation,
            Some(&hardware),
            [
                "Hardware",
                "Hardware › Installation (retired)",
                "Software (retired)",
                "Software › Licences (retired)",
            ],
        ),
        (
            &installation,
            None,
            [
                "Hardware",
                "Installation (retired)",
                "Software (retired)",
                "Software › Licences (retired)",
            ],
        ),
        (
            &installation,
            Some(&software),
            [
                "Hardware",
                "Software (retired)",
                "Software › Installation (retired)",
                "Software › Licences (retired)",
            ],
        ),
        (
            &licences,
            Some(&hardware),
            [
                "Hardware",
                "Hardware › Licences (retired)",
                "Software (retired)",
                "Software › Installation (retired)",
            ],
        ),
    ] {
        let (status, json) = move_to(&admin, id, parent.map(String::as_str)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
        assert_eq!(retirement(&admin).await, expected);
    }

    let (status, json) = on_topic(&admin, &licences, "bring-back").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        retirement(&admin).await,
        [
            "Hardware",
            "Hardware › Licences",
            "Software (retired)",
            "Software › Installation (retired)",
        ]
    );
}

/// The levels under a topic count its retired topics too, which keep their place in the list: a
/// move that would take a retired topic under it to a fourth level is refused.
#[sqlx::test]
async fn retired_topics_under_a_moved_one_count_toward_the_three_levels(db: PgPool) {
    let admin = Client::new(&db).await;
    let software = add(&admin, None, "Software", "Software").await;
    let installation = add(&admin, Some(&software), "Installation", "Installazione").await;
    let office = add(
        &admin,
        Some(&installation),
        "Office suite",
        "Suite per ufficio",
    )
    .await;
    let hardware = add(&admin, None, "Hardware", "Hardware").await;
    let (status, json) = on_topic(&admin, &office, "retire").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    assert_eq!(
        refused(
            &admin,
            "PUT",
            &format!("/api/topics/{software}/parent"),
            json!({"parent_id": hardware})
        )
        .await,
        (
            StatusCode::CONFLICT,
            "Topics go at most three levels deep, and the topics under Software would go deeper \
             under Hardware: move it higher up."
                .to_owned()
        )
    );
    assert_eq!(
        retirement(&admin).await,
        [
            "Hardware",
            "Software",
            "Software › Installation",
            "Software › Installation › Office suite (retired)",
        ]
    );
}
