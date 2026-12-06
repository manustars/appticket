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
                "retired_at": null,
                "children": [{
                    "id": unlock,
                    "parent_id": account,
                    "names": {"en": "Unlock", "it": "Sblocco"},
                    "path": {"en": "Account › Unlock", "it": "Account › Sblocco"},
                    "seen_by_requesters": true,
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

/// Managing topics is a permission roles are given like any other: an agent whose role lacks it
/// reads the list but neither adds nor renames a topic, and one whose role holds it does both.
#[sqlx::test]
async fn managing_topics_needs_its_permission(db: PgPool) {
    let admin = Client::new(&db).await;
    let mail = add(&admin, None, "Mail", "Posta").await;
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

    let printing = json!({"names": {"en": "Printing", "it": "Stampa"}});
    let refusal = (
        StatusCode::FORBIDDEN,
        "Your role does not allow managing topics.".to_owned(),
    );
    assert_eq!(
        refused(&catalog, "POST", "/api/topics", printing.clone()).await,
        refusal
    );
    assert_eq!(
        refused(
            &catalog,
            "PUT",
            &format!("/api/topics/{mail}/names"),
            printing.clone()
        )
        .await,
        refusal
    );
    assert_eq!(paths(&catalog).await, ["Mail / Posta"]);

    let (status, json) = keeper.call("POST", "/api/topics", Some(printing)).await;
    assert_eq!(status, StatusCode::CREATED, "{json}");
    let (status, json) = keeper
        .call(
            "PUT",
            &format!("/api/topics/{mail}/names"),
            Some(json!({"names": {"en": "E-mail", "it": "Posta elettronica"}})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        paths(&catalog).await,
        ["E-mail / Posta elettronica", "Printing / Stampa"]
    );
}

/// The list belongs to the whole help desk: an agent limited to some customers is refused adding
/// and renaming topics whatever their role allows, even before the topic is looked for, and still
/// reads the list, which says nothing of any customer, as tickets will carry its topics.
#[sqlx::test]
async fn a_limited_agent_reads_the_list_but_does_not_change_it(db: PgPool) {
    let admin = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let mail = add(&admin, None, "Mail", "Posta").await;
    let lena = agent_with(
        &db,
        "lena@northgate.test",
        &Permission::ALL,
        &CustomerAccess::Only(vec![brightfield]),
    )
    .await;

    let printing = json!({"names": {"en": "Printing", "it": "Stampa"}});
    let refusal = (
        StatusCode::FORBIDDEN,
        "Only an agent with access to all customers can manage topics.".to_owned(),
    );
    assert_eq!(
        refused(&lena, "POST", "/api/topics", printing.clone()).await,
        refusal
    );
    for topic in [mail, Uuid::new_v4().to_string()] {
        assert_eq!(
            refused(
                &lena,
                "PUT",
                &format!("/api/topics/{topic}/names"),
                printing.clone()
            )
            .await,
            refusal
        );
    }
    assert_eq!(paths(&lena).await, ["Mail / Posta"]);
}
