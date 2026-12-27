//! Finding requesters by name or address across the customers of the agent's customer access
//! (ADR 0012), as the field of the bar that finds things asks.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{AppState, Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::testing;

/// Two customers with a requester of the same family name each.
struct Requesters {
    /// An Administrator, with access to all customers.
    admin: Client,
    brightfield: Uuid,
    oakmont: Uuid,
    /// Ada Marsh of Brightfield, with two addresses.
    ada: Uuid,
    /// Otto Marsh of Oakmont.
    otto: Uuid,
}

async fn named(admin: &Client, requester: Uuid, name: &str) {
    let (status, body) = admin
        .call(
            "PUT",
            &format!("/api/requesters/{requester}"),
            Some(json!({"name": name})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

async fn requesters(db: &PgPool) -> Requesters {
    let admin = Client::new(db).await;
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    named(&admin, ada, "Ada Marsh").await;
    let (status, body) = admin
        .call(
            "POST",
            &format!("/api/requesters/{ada}/addresses"),
            Some(json!({"address": "front.desk@brightfield.test"})),
        )
        .await;
    assert!(status.is_success(), "{body}");
    let otto = testing::requester(db, oakmont, "otto@oakmont.test").await;
    named(&admin, otto, "Otto Marsh").await;
    Requesters {
        admin,
        brightfield,
        oakmont,
        ada,
        otto,
    }
}

async fn limited_to(db: &PgPool, customers: Vec<Uuid>) -> Client {
    // Reading requesters needs no permission of the role, only the customer access.
    agent_with(
        db,
        "lena@northgate.test",
        &[],
        &CustomerAccess::Only(customers),
    )
    .await
}

fn ids(found: &Value) -> Vec<Value> {
    found
        .as_array()
        .unwrap()
        .iter()
        .map(|requester| requester["id"].clone())
        .collect()
}

#[sqlx::test]
async fn requesters_are_found_by_name_or_by_any_address(db: PgPool) {
    let r = requesters(&db).await;
    let ada_by = |address: &str| {
        json!([{"id": r.ada, "name": "Ada Marsh", "address": address,
                "customer_name": "Brightfield", "customer_offboarded": false,
                "departed": false}])
    };
    // By name whatever the case, with the address registered first.
    assert_eq!(
        r.admin.get("/api/requesters?q=%20aDA%20m").await,
        ada_by("ada@brightfield.test")
    );
    // By an address that is not the first: the row says the one that was found.
    assert_eq!(
        r.admin.get("/api/requesters?q=front.desk").await,
        ada_by("front.desk@brightfield.test")
    );
    assert_eq!(
        ids(&r.admin.get("/api/requesters?q=marsh").await),
        [json!(r.ada), json!(r.otto)]
    );
    assert_eq!(r.admin.get("/api/requesters?q=nobody").await, json!([]));
}

#[sqlx::test]
async fn requesters_outside_the_customer_access_are_not_found(db: PgPool) {
    let r = requesters(&db).await;
    let lena = limited_to(&db, vec![r.brightfield]).await;
    assert_eq!(
        ids(&lena.get("/api/requesters?q=marsh").await),
        [json!(r.ada)]
    );
    for query in ["otto", "otto%40oakmont.test", "Otto%20Marsh"] {
        let uri = format!("/api/requesters?q={query}");
        assert_eq!(ids(&r.admin.get(&uri).await), [json!(r.otto)], "{query}");
        assert_eq!(lena.get(&uri).await, json!([]), "{query}");
    }
}

#[sqlx::test]
async fn an_agent_with_access_to_no_customer_finds_no_requester(db: PgPool) {
    requesters(&db).await;
    let lena = limited_to(&db, vec![]).await;
    assert_eq!(lena.get("/api/requesters?q=marsh").await, json!([]));
}

#[sqlx::test]
async fn requesters_of_an_offboarded_customer_are_marked(db: PgPool) {
    let r = requesters(&db).await;
    let (status, body) = r
        .admin
        .call(
            "POST",
            &format!("/api/customers/{}/offboard", r.brightfield),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let found = r.admin.get("/api/requesters?q=marsh").await;
    assert_eq!(ids(&found), [json!(r.ada), json!(r.otto)]);
    assert_eq!(found[0]["customer_offboarded"], json!(true));
    assert_eq!(found[1]["customer_offboarded"], json!(false));
}

/// Their page is still there, for their history and to bring them back.
#[sqlx::test]
async fn departed_requesters_are_found_last_and_marked(db: PgPool) {
    let r = requesters(&db).await;
    let (status, body) = r
        .admin
        .call("POST", &format!("/api/requesters/{}/depart", r.ada), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let found = r.admin.get("/api/requesters?q=marsh").await;
    assert_eq!(ids(&found), [json!(r.otto), json!(r.ada)]);
    assert_eq!(found[0]["departed"], json!(false));
    assert_eq!(found[1]["departed"], json!(true));
}

#[sqlx::test]
async fn percent_and_underscore_stand_for_themselves(db: PgPool) {
    let r = requesters(&db).await;
    for query in ["%25", "_", "a_a", "%5C"] {
        let uri = format!("/api/requesters?q={query}");
        assert_eq!(r.admin.get(&uri).await, json!([]), "{query}");
    }
    named(&r.admin, r.otto, "Otto 100% Marsh_").await;
    for query in ["100%25", "marsh_"] {
        let uri = format!("/api/requesters?q={query}");
        assert_eq!(ids(&r.admin.get(&uri).await), [json!(r.otto)], "{query}");
    }
}

#[sqlx::test]
async fn at_most_twenty_requesters_are_given(db: PgPool) {
    let r = requesters(&db).await;
    for n in 0..21 {
        testing::requester(&db, r.brightfield, &format!("till{n:02}@brightfield.test")).await;
    }
    let found = r.admin.get("/api/requesters?q=till").await;
    let found = found.as_array().unwrap();
    assert_eq!(found.len(), 20);
    // Without a name, by their address.
    assert_eq!(found[0]["address"], json!("till00@brightfield.test"));
    assert_eq!(found[0]["name"], json!(null));
}

#[sqlx::test]
async fn a_search_for_nothing_is_refused_and_so_is_one_without_a_session(db: PgPool) {
    let r = requesters(&db).await;
    for uri in [
        "/api/requesters",
        "/api/requesters?q=",
        "/api/requesters?q=%20%20",
        "/api/requesters?q=ada%00",
    ] {
        let (status, body) = r.admin.call("GET", uri, None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{uri}: {body}");
        assert!(body["error"].is_string(), "{uri}: {body}");
    }
    let stranger = Client::anonymous(AppState::for_tests(&db));
    let (status, _) = stranger.call("GET", "/api/requesters?q=ada", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

/// Counted in characters, whatever their size, and without the spaces around the text.
#[sqlx::test]
async fn a_text_of_more_than_two_hundred_characters_is_refused(db: PgPool) {
    let r = requesters(&db).await;
    let uri = |length: usize| format!("/api/requesters?q=%20{}", "%C3%A8".repeat(length));
    assert_eq!(r.admin.get(&uri(200)).await, json!([]));
    let (status, body) = r.admin.call("GET", &uri(201), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("200 characters"),
        "{body}"
    );
}

/// The address Ada left behind is then of a requester of Oakmont, and finds nobody of Brightfield.
#[sqlx::test]
async fn an_address_passed_to_another_customer_is_found_there_only(db: PgPool) {
    let r = requesters(&db).await;
    let (status, body) = r
        .admin
        .call("POST", &format!("/api/requesters/{}/depart", r.ada), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let (status, created) = r
        .admin
        .call(
            "POST",
            &format!("/api/customers/{}/requesters", r.oakmont),
            Some(json!({"email": "ada@brightfield.test", "name": "Ada Marsh"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let lena = limited_to(&db, vec![r.brightfield]).await;

    let by_address = "/api/requesters?q=ada%40brightfield.test";
    assert_eq!(ids(&r.admin.get(by_address).await), [created["id"].clone()]);
    assert_eq!(lena.get(by_address).await, json!([]));
    let by_name = lena.get("/api/requesters?q=ada%20marsh").await;
    assert_eq!(ids(&by_name), [json!(r.ada)]);
    assert_eq!(by_name[0]["address"], json!("front.desk@brightfield.test"));
}

#[sqlx::test]
async fn a_merged_requester_is_found_as_the_one_that_remains(db: PgPool) {
    let r = requesters(&db).await;
    let twin = testing::requester(&db, r.brightfield, "ada.marsh@brightfield.test").await;
    let (status, body) = r
        .admin
        .call(
            "POST",
            &format!("/api/requesters/{}/merge", r.ada),
            Some(json!({"requester_id": twin})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let found = r.admin.get("/api/requesters?q=ada.marsh%40").await;
    assert_eq!(ids(&found), [json!(r.ada)]);
    assert_eq!(found[0]["address"], json!("ada.marsh@brightfield.test"));
}

/// Those outside the access take no place among the twenty.
#[sqlx::test]
async fn the_limit_is_made_of_requesters_within_the_access(db: PgPool) {
    let r = requesters(&db).await;
    for n in 0..21 {
        testing::requester(&db, r.oakmont, &format!("aa{n:02}.till@oakmont.test")).await;
    }
    let till = testing::requester(&db, r.brightfield, "till@brightfield.test").await;
    let lena = limited_to(&db, vec![r.brightfield]).await;
    assert_eq!(
        ids(&lena.get("/api/requesters?q=till").await),
        [json!(till)]
    );
}
