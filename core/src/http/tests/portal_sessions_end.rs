//! A requester's portal sessions end at once when the help desk departs them, moves them to
//! another customer, merges them into another requester or offboards their customer, and those
//! opened with an address when it is taken from them (docs/domain-rules.md, "Portal"; ADR 0017).
//! Everyone else stays signed in.

use axum::http::StatusCode;
use serde_json::json;
use sqlx::PgPool;
use uuid::Uuid;

use super::Client;
use super::portal_sessions::signed_out;
use crate::testing;

/// Brightfield with Ada and her colleague Kim, and Oakmont with Otto, each signed in to the portal;
/// Marco, an Administrator, makes the changes.
struct Desk {
    brightfield: Uuid,
    oakmont: Uuid,
    ada_id: Uuid,
    kim_id: Uuid,
    ada: Client,
    kim: Client,
    otto: Client,
    marco: Client,
}

async fn desk(db: &PgPool) -> Desk {
    let brightfield = testing::customer(db, "Brightfield").await;
    let oakmont = testing::customer(db, "Oakmont").await;
    let ada_id = testing::requester(db, brightfield, "ada@brightfield.test").await;
    let kim_id = testing::requester(db, brightfield, "kim@brightfield.test").await;
    testing::requester(db, oakmont, "otto@oakmont.test").await;
    Desk {
        brightfield,
        oakmont,
        ada_id,
        kim_id,
        ada: Client::requester(db, "ada@brightfield.test").await,
        kim: Client::requester(db, "kim@brightfield.test").await,
        otto: Client::requester(db, "otto@oakmont.test").await,
        marco: Client::new(db).await,
    }
}

/// What the portal answers `client` for the session.
async fn session(client: &Client) -> (StatusCode, serde_json::Value) {
    client.call("GET", "/api/portal/session", None).await
}

/// Each of `clients` is still signed in.
async fn still_signed_in(clients: &[(&str, &Client)]) {
    for (who, client) in clients {
        let (status, body) = session(client).await;
        assert_eq!(status, StatusCode::OK, "{who}: {body}");
    }
}

#[sqlx::test]
async fn departing_a_requester_ends_their_portal_sessions(db: PgPool) {
    let d = desk(&db).await;
    let elsewhere = Client::requester(&db, "ada@brightfield.test").await;
    let (status, body) = d
        .marco
        .call(
            "POST",
            &format!("/api/requesters/{}/depart", d.ada_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(session(&d.ada).await, signed_out());
    assert_eq!(session(&elsewhere).await, signed_out(), "in every browser");
    still_signed_in(&[("Kim", &d.kim), ("Otto", &d.otto)]).await;
}

#[sqlx::test]
async fn moving_a_requester_from_their_page_ends_their_portal_sessions(db: PgPool) {
    let d = desk(&db).await;
    let (status, body) = d
        .marco
        .call(
            "POST",
            &format!("/api/requesters/{}/move", d.ada_id),
            Some(json!({"customer_id": d.oakmont})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(session(&d.ada).await, signed_out());
    still_signed_in(&[("Kim", &d.kim), ("Otto", &d.otto)]).await;
}

#[sqlx::test]
async fn moving_one_of_a_requester_s_tickets_with_them_ends_their_portal_sessions(db: PgPool) {
    let d = desk(&db).await;
    let ticket = testing::ticket(&db, d.brightfield, Some(d.ada_id), "t1@brightfield.test").await;
    let (status, body) = d
        .marco
        .call(
            "PUT",
            &format!("/api/tickets/{ticket}/customer"),
            Some(json!({"customer_id": d.oakmont, "requester": "move"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(session(&d.ada).await, signed_out());
    still_signed_in(&[("Kim", &d.kim), ("Otto", &d.otto)]).await;
}

/// A ticket moved alone leaves its requester where they are, and signed in.
#[sqlx::test]
async fn moving_a_ticket_without_its_requester_leaves_them_signed_in(db: PgPool) {
    let d = desk(&db).await;
    let ticket = testing::ticket(&db, d.brightfield, Some(d.ada_id), "t1@brightfield.test").await;
    let (status, body) = d
        .marco
        .call(
            "PUT",
            &format!("/api/tickets/{ticket}/customer"),
            Some(json!({"customer_id": d.oakmont, "requester": "remove"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    still_signed_in(&[("Ada", &d.ada), ("Kim", &d.kim), ("Otto", &d.otto)]).await;
}

/// The requester merged away is signed out; the one who remains stays signed in.
#[sqlx::test]
async fn merging_a_requester_ends_the_merged_one_s_portal_sessions(db: PgPool) {
    let d = desk(&db).await;
    let (status, body) = d
        .marco
        .call(
            "POST",
            &format!("/api/requesters/{}/merge", d.kim_id),
            Some(json!({"requester_id": d.ada_id})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(session(&d.ada).await, signed_out());
    still_signed_in(&[("Kim, who remains", &d.kim), ("Otto", &d.otto)]).await;
}

#[sqlx::test]
async fn offboarding_a_customer_ends_the_portal_sessions_of_all_its_requesters(db: PgPool) {
    let d = desk(&db).await;
    let (status, body) = d
        .marco
        .call(
            "POST",
            &format!("/api/customers/{}/offboard", d.brightfield),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(session(&d.ada).await, signed_out());
    assert_eq!(session(&d.kim).await, signed_out());
    still_signed_in(&[("Otto, of another customer", &d.otto)]).await;
}

/// The requester signed in to the portal with `address` in a session stored as the core of an
/// earlier version stored them, before the database is migrated further: their browser.
async fn opened_before(db: &PgPool, requester: Uuid, address: &str) -> Client {
    let token = "a-session-opened-before";
    sqlx::query(
        "INSERT INTO requester_sessions
             (token_hash, requester_id, address, created_at, last_active_at)
         VALUES ($1, $2, $3, $4, $4)",
    )
    .bind(crate::auth::token_hash(token))
    .bind(requester)
    .bind(address)
    .bind(crate::auth::tests::now())
    .execute(db)
    .await
    .unwrap();
    Client::with_cookie(
        crate::http::AppState::for_tests(db),
        &format!("{}={token}", crate::portal::SESSION_COOKIE),
    )
}

/// Upgrading ends every portal session opened before, when sessions did not end so: which
/// requesters were moved since cannot be told, so every requester signs in again.
#[sqlx::test(migrations = false)]
async fn the_upgrade_ends_every_portal_session_opened_before(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "portal sessions end")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let ada = opened_before(&db, ada, "ada@brightfield.test").await;
    assert_eq!(session(&ada).await.0, StatusCode::OK);

    migrator.run(&db).await.unwrap();
    assert_eq!(session(&ada).await, signed_out());
}

/// The sessions open when the portal's sessions began to record how they were opened count as
/// opened with an e-mail link: they stay open, and end when the e-mail link is switched off.
#[sqlx::test(migrations = false)]
async fn sessions_opened_before_they_recorded_how_count_as_opened_with_a_link(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "portal sign in settings")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let ada = opened_before(&db, ada, "ada@brightfield.test").await;

    migrator.run(&db).await.unwrap();
    assert_eq!(session(&ada).await.0, StatusCode::OK);
    crate::email_link::switch_off(&db, true).await.unwrap();
    assert_eq!(session(&ada).await, signed_out());
}

/// Removing an address from a requester ends at once every session opened with it, however the
/// agent writes it; the requester's sessions opened with their other addresses stay. A removal
/// refused ends nothing.
#[sqlx::test]
async fn removing_an_address_ends_the_sessions_opened_with_it(db: PgPool) {
    let d = desk(&db).await;
    let addresses = format!("/api/requesters/{}/addresses", d.ada_id);
    let (status, body) = d
        .marco
        .call("DELETE", &format!("{addresses}/ada@brightfield.test"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "her only address: {body}");
    still_signed_in(&[("Ada", &d.ada)]).await;

    let (status, body) = d
        .marco
        .call(
            "POST",
            &addresses,
            Some(json!({"address": "Ada@Home.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let at_home = Client::requester(&db, "ada@home.test").await;
    let elsewhere = Client::requester(&db, "ada@home.test").await;

    let (status, body) = d
        .marco
        .call("DELETE", &format!("{addresses}/ADA@home.test"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(session(&at_home).await, signed_out());
    assert_eq!(session(&elsewhere).await, signed_out(), "in every browser");
    still_signed_in(&[
        ("Ada, with her other address", &d.ada),
        ("Kim", &d.kim),
        ("Otto", &d.otto),
    ])
    .await;
}
