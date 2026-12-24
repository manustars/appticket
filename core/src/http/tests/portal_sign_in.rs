//! Requesters sign in to the portal with a link sent by e-mail to one of their addresses, valid
//! for 15 minutes and once (docs/domain-rules.md, "Portal"; ADR 0017).

use std::sync::Arc;

use axum::http::{StatusCode, header};
use lettre::transport::stub::AsyncStubTransport;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::portal_sessions::signed_out;
use super::{Client, Logs};
use crate::http::AppState;
use crate::testing;

/// Ada Fenwright, a requester of Brightfield with the address `ada@brightfield.test`.
async fn ada(db: &PgPool) -> Uuid {
    brightfield_with_ada(db).await.1
}

/// Brightfield, and Ada Fenwright, its requester with the address `ada@brightfield.test`.
async fn brightfield_with_ada(db: &PgPool) -> (Uuid, Uuid) {
    let brightfield = testing::customer(db, "Brightfield").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    sqlx::query("UPDATE requesters SET name = 'Ada Fenwright' WHERE id = $1")
        .bind(ada)
        .execute(db)
        .await
        .unwrap();
    (brightfield, ada)
}

/// Asks for a link to `address` from a portal page in `language`, and waits for the link to be
/// sent, which the core does once it has answered.
async fn ask_link(portal: &Client, address: &str, language: &str) -> (StatusCode, Value) {
    let answer = portal
        .call(
            "POST",
            "/api/portal/sign-in-link",
            Some(json!({"address": address, "language": language})),
        )
        .await;
    portal.state.settle().await;
    answer
}

/// The e-mails waiting in the queue for `address`: subject and text.
async fn queued_mail(db: &PgPool, address: &str) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT subject, body_text FROM portal_sign_in_mail WHERE to_address = $1
         ORDER BY created_at",
    )
    .bind(address)
    .fetch_all(db)
    .await
    .unwrap()
}

/// The link in the only e-mail queued for `address`.
async fn queued_link(db: &PgPool, address: &str) -> String {
    let mail = queued_mail(db, address).await;
    assert_eq!(mail.len(), 1, "{mail:?}");
    link_in(&mail[0].1)
}

/// A link to sign in, asked for `address` from a portal page in English.
async fn link_for(state: &AppState, address: &str) -> String {
    ask_link(&Client::anonymous(state.clone()), address, "en").await;
    queued_link(&state.db, address).await
}

/// The portal's link in an e-mail's text.
fn link_in(text: &str) -> String {
    text.split_whitespace()
        .find(|word| word.starts_with("https://helpdesk.example.com/portal/"))
        .unwrap_or_else(|| panic!("no link in {text:?}"))
        .to_owned()
}

/// The token of a portal link, which the portal's page sends to the core.
fn token_of(link: &str) -> String {
    link.rsplit_once("#/sign-in/")
        .unwrap_or_else(|| panic!("not a sign-in link: {link}"))
        .1
        .to_owned()
}

/// Follows the link from a browser whose portal speaks `language`: the status, the cookie the
/// answer sets, if any, and its body.
async fn follow(
    portal: &Client,
    link: &str,
    language: &str,
) -> (StatusCode, Option<String>, Value) {
    let (status, headers, body) = portal
        .call_with_headers(
            "POST",
            "/api/portal/session",
            Some(json!({"token": token_of(link), "language": language})),
        )
        .await;
    let cookie = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|v| v.to_str().unwrap().to_owned())
        .find(|line| line.starts_with(&format!("{}=", crate::portal::SESSION_COOKIE)));
    (status, cookie, body)
}

/// A browser on the portal, signed in with the cookie a followed link set.
fn signed_in(state: &AppState, set_cookie: &str) -> Client {
    Client::with_cookie(state.clone(), set_cookie.split(';').next().unwrap())
}

#[sqlx::test]
async fn a_requester_signs_in_with_the_link_sent_to_their_address(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));

    let (status, body) = ask_link(&portal, " Ada@Brightfield.test ", "en").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let mail = queued_mail(&db, "ada@brightfield.test").await;
    assert_eq!(mail.len(), 1);
    let (subject, text) = &mail[0];
    assert_eq!(subject, "Your link to sign in to the Help desk portal");
    assert!(text.starts_with("Hello Ada Fenwright,"), "{text}");
    assert!(text.contains("15 minutes"), "{text}");

    let (status, cookie, body) = follow(&portal, &link_in(text), "en").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let session = json!({
        "name": "Ada Fenwright",
        "address": "ada@brightfield.test",
        "customer": "Brightfield",
        "language": "en",
    });
    assert_eq!(body, session);
    let ada = signed_in(&portal.state, &cookie.expect("a session cookie"));
    assert_eq!(ada.get("/api/portal/session").await, session);
}

/// Moves the portal's clock forward by `seconds`.
fn later(state: &AppState, seconds: u64) {
    state
        .session_limits
        .clock()
        .advance(std::time::Duration::from_secs(seconds));
}

#[sqlx::test]
async fn a_link_works_once(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let link = queued_link(&db, "ada@brightfield.test").await;

    let (status, cookie, _) = follow(&portal, &link, "en").await;
    assert_eq!(status, StatusCode::OK);
    assert!(cookie.is_some());
    let (status, cookie, body) = follow(&portal, &link, "en").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(cookie, None);
}

/// Signing in again in a browser that has a session ends that session: the cookie the browser had
/// opens nothing any more. A link refused leaves it as it was.
#[sqlx::test]
async fn signing_in_again_ends_the_session_the_browser_had(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let (_, cookie, _) = follow(
        &portal,
        &queued_link(&db, "ada@brightfield.test").await,
        "en",
    )
    .await;
    let before = signed_in(&portal.state, &cookie.unwrap());

    assert_eq!(
        follow(
            &before,
            "https://helpdesk.example.com/portal/#/sign-in/unknown",
            "en"
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        before.get("/api/portal/session").await["address"],
        "ada@brightfield.test"
    );

    ask_link(&portal, "ada@brightfield.test", "en").await;
    let mail = queued_mail(&db, "ada@brightfield.test").await;
    let (status, cookie, _) = follow(&before, &link_in(&mail.last().unwrap().1), "en").await;
    assert_eq!(status, StatusCode::OK);
    let after = signed_in(&portal.state, &cookie.unwrap());
    assert_eq!(
        before.call("GET", "/api/portal/session", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        after.get("/api/portal/session").await["address"],
        "ada@brightfield.test"
    );
    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM requester_sessions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(sessions, 1);
}

/// A link works up to 15 minutes after it was asked for, and not from then on.
#[sqlx::test]
async fn a_link_ends_15_minutes_after_it_was_asked_for(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let first = queued_link(&db, "ada@brightfield.test").await;
    later(&portal.state, 15 * 60 - 1);
    assert_eq!(follow(&portal, &first, "en").await.0, StatusCode::OK);

    ask_link(&portal, "ada@brightfield.test", "en").await;
    let second = queued_link(&db, "ada@brightfield.test").await;
    later(&portal.state, 15 * 60);
    let (status, cookie, _) = follow(&portal, &second, "en").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(cookie, None);
}

/// A token that is no link's, or nothing like one, is refused as a used link is.
#[sqlx::test]
async fn a_token_of_no_link_is_refused(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    for token in ["0123456789abcdef0123456789abcdef", ""] {
        let (status, body) = portal
            .call(
                "POST",
                "/api/portal/session",
                Some(json!({"token": token, "language": "en"})),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{token:?}");
        assert_eq!(body, json!({"error": "Not signed in."}));
    }
}

/// An address of no requester gets no e-mail, and the answer a requester's address gets.
#[sqlx::test]
async fn an_address_of_nobody_gets_nothing_and_the_same_answer(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    let known = ask_link(&portal, "ada@brightfield.test", "en").await;
    let unknown = ask_link(&portal, "nobody@brightfield.test", "en").await;
    assert_eq!(unknown, known);
    assert!(queued_mail(&db, "nobody@brightfield.test").await.is_empty());
}

#[sqlx::test]
async fn what_is_not_an_address_is_refused(db: PgPool) {
    let portal = Client::anonymous(AppState::for_tests(&db));
    let (status, body) = ask_link(&portal, "ada at brightfield", "en").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body,
        json!({"error": "\"ada at brightfield\" is not an e-mail address."})
    );
}

/// Without the help desk's public address or its own address, the deployment says nothing a link
/// could lead to or come from: every address is answered the same, with the reason.
#[sqlx::test]
async fn no_links_without_the_help_desk_s_addresses(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState {
        portal_links: None,
        ..AppState::for_tests(&db)
    });
    let expected = (
        StatusCode::SERVICE_UNAVAILABLE,
        json!({
            "error": "The help desk cannot send sign-in links: write to it by e-mail.",
            "code": "sign_in_links_unavailable",
        }),
    );
    for address in ["ada@brightfield.test", "nobody@brightfield.test"] {
        assert_eq!(ask_link(&portal, address, "en").await, expected);
    }
    assert!(queued_mail(&db, "ada@brightfield.test").await.is_empty());
}

/// A departed requester, or one of an offboarded customer, gets no link; nor does a link sent
/// before work once they have departed or been offboarded, or for an address taken from them.
#[sqlx::test]
async fn who_may_not_enter_gets_no_link_and_cannot_follow_one(db: PgPool) {
    let ada = ada(&db).await;
    let brightfield: Uuid = sqlx::query_scalar("SELECT customer_id FROM requesters WHERE id = $1")
        .bind(ada)
        .fetch_one(&db)
        .await
        .unwrap();
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, oakmont, "eli@oakmont.test").await;
    let agent = Client::new(&db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{kim}/addresses"),
            Some(json!({"address": "kim.desk@brightfield.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let portal = Client::anonymous(AppState::for_tests(&db));
    for address in [
        "ada@brightfield.test",
        "eli@oakmont.test",
        "kim.desk@brightfield.test",
    ] {
        ask_link(&portal, address, "en").await;
    }
    let ada_link = queued_link(&db, "ada@brightfield.test").await;
    let eli_link = queued_link(&db, "eli@oakmont.test").await;
    let desk_link = queued_link(&db, "kim.desk@brightfield.test").await;

    for (method, uri) in [
        ("POST", format!("/api/requesters/{ada}/depart")),
        ("POST", format!("/api/customers/{oakmont}/offboard")),
        (
            "DELETE",
            format!("/api/requesters/{kim}/addresses/kim.desk@brightfield.test"),
        ),
    ] {
        let (status, body) = agent.call(method, &uri, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{uri}: {body}");
    }
    for link in [ada_link, eli_link, desk_link] {
        let (status, cookie, _) = follow(&portal, &link, "en").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{link}");
        assert_eq!(cookie, None);
    }

    // Asked again, they get nothing.
    for address in ["ada@brightfield.test", "eli@oakmont.test"] {
        assert_eq!(
            ask_link(&portal, address, "en").await.0,
            StatusCode::ACCEPTED
        );
        assert!(queued_mail(&db, address).await.is_empty(), "{address}");
    }
}

/// A link followed while the requester's customer is being offboarded leaves no live session: the
/// offboarding waits for the session and ends it.
#[sqlx::test]
async fn a_link_followed_while_the_customer_is_offboarded_leaves_no_session(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        follow_a_link_while_the_customer_is_offboarded(db),
    )
    .await
    .expect("the sign-in and the offboarding did not end in time");
}

async fn follow_a_link_while_the_customer_is_offboarded(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let agent = Client::new(&db).await;
    let state = AppState::for_tests(&db);
    let link = link_for(&state, "ada@brightfield.test").await;

    // Another change holds Ada, so that the sign-in waits for her once it has her customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada)
        .execute(&mut *holding)
        .await
        .unwrap();
    let following = tokio::spawn({
        let state = state.clone();
        async move { follow(&Client::anonymous(state), &link, "en").await }
    });
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the sign-in did not wait for Ada"
    );
    let offboarding = tokio::spawn(async move {
        agent
            .call(
                "POST",
                &format!("/api/customers/{brightfield}/offboard"),
                None,
            )
            .await
    });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the offboarding did not wait for the sign-in"
    );
    holding.commit().await.unwrap();

    let (status, cookie, body) = following.await.unwrap();
    let (offboarded, why) = offboarding.await.unwrap();
    assert_eq!(offboarded, StatusCode::NO_CONTENT, "{why}");
    // The offboarding ends the session once the sign-in has opened it, before or after the sign-in
    // reads it back for its answer: either the cookie it set is signed out, or it set none.
    match cookie {
        Some(cookie) => {
            assert_eq!(status, StatusCode::OK, "{body}");
            assert_eq!(
                signed_in(&state, &cookie)
                    .call("GET", "/api/portal/session", None)
                    .await,
                signed_out()
            );
        }
        None => assert_eq!((status, body), signed_out()),
    }
}

/// A link followed while its requester is merged into another one leaves no session, and is
/// refused as a link already used: the sign-in waits for the merge, which ends the requester's
/// links with them.
#[sqlx::test]
async fn a_link_followed_while_the_requester_is_merged_is_refused(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(30),
        follow_a_link_while_the_requester_is_merged(db),
    )
    .await
    .expect("the sign-in and the merge did not end in time");
}

async fn follow_a_link_while_the_requester_is_merged(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    let kim = testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let agent = Client::new(&db).await;
    let state = AppState::for_tests(&db);
    let link = link_for(&state, "ada@brightfield.test").await;

    // Another change holds Kim, so that the merge of Ada into her waits once it has their
    // customer.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(kim)
        .execute(&mut *holding)
        .await
        .unwrap();
    let merging = tokio::spawn(async move {
        agent
            .call(
                "POST",
                &format!("/api/requesters/{kim}/merge"),
                Some(json!({"requester_id": ada})),
            )
            .await
    });
    assert!(
        testing::some_statement_waits_for_a_lock(&db).await,
        "the merge did not wait for Kim"
    );
    let following = tokio::spawn({
        let state = state.clone();
        async move { follow(&Client::anonymous(state), &link, "en").await }
    });
    assert!(
        testing::statements_wait_for_locks(&db, 2).await,
        "the sign-in did not wait for the merge"
    );
    holding.commit().await.unwrap();

    let (merged, why) = merging.await.unwrap();
    assert_eq!(merged, StatusCode::NO_CONTENT, "{why}");
    let (status, cookie, body) = following.await.unwrap();
    assert_eq!((status, body), signed_out());
    assert_eq!(cookie, None);
}

/// The e-mail goes out through the loop that delivers the outbox. Once sent, the queue keeps
/// nothing of it, its link's token in clear included; the link still works.
#[sqlx::test]
async fn the_e_mail_is_delivered_then_forgotten(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let link = queued_link(&db, "ada@brightfield.test").await;
    let clock = portal.state.session_limits.clock();

    let transport = AsyncStubTransport::new_ok();
    let sent = crate::outbound::deliver_due(&db, &transport, clock, None).await;
    assert_eq!(sent.unwrap(), 1);
    let delivered = transport.messages().await;
    assert_eq!(delivered.len(), 1);
    let (envelope, raw) = &delivered[0];
    let to: Vec<String> = envelope.to().iter().map(ToString::to_string).collect();
    assert_eq!(to, ["ada@brightfield.test"]);
    assert!(
        raw.contains("Subject: Your link to sign in to the Help desk portal"),
        "{raw}"
    );
    assert!(
        raw.contains("From: \"Help desk\" <helpdesk@helpdesk.test>"),
        "{raw}"
    );
    // Long lines are folded in the encoded text.
    assert!(raw.replace("=\r\n", "").contains(&link), "{raw}");

    assert!(queued_mail(&db, "ada@brightfield.test").await.is_empty());
    let again = crate::outbound::deliver_due(&db, &transport, clock, None).await;
    assert_eq!(again.unwrap(), 0);
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);
}

/// An e-mail that could not be sent is tried again after a while, as replies are.
#[sqlx::test]
async fn an_e_mail_not_sent_is_tried_again(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let clock = portal.state.session_limits.clock();
    let broken = AsyncStubTransport::new_error();
    let working = AsyncStubTransport::new_ok();

    let status = crate::outbound::tracker("smtp://127.0.0.1:9").unwrap();
    let sent = crate::outbound::deliver_due(&db, &broken, clock, Some(&status)).await;
    assert_eq!(sent.unwrap(), 0);
    assert!(
        status.snapshot().last_error.is_some(),
        "the failure is recorded"
    );
    assert_eq!(queued_mail(&db, "ada@brightfield.test").await.len(), 1);
    let sent = crate::outbound::deliver_due(&db, &working, clock, None).await;
    assert_eq!(sent.unwrap(), 0, "not yet");
    later(&portal.state, 30);
    let sent = crate::outbound::deliver_due(&db, &working, clock, None).await;
    assert_eq!(sent.unwrap(), 1);
}

/// An e-mail still unsent when its link ends is not sent any more, and goes with its link, so
/// that the queue does not keep its token in clear.
#[sqlx::test]
async fn an_e_mail_unsent_goes_with_its_link(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let clock = portal.state.session_limits.clock();
    let broken = AsyncStubTransport::new_error();
    crate::outbound::deliver_due(&db, &broken, clock, None)
        .await
        .unwrap();

    later(&portal.state, 15 * 60);
    let working = AsyncStubTransport::new_ok();
    let sent = crate::outbound::deliver_due(&db, &working, clock, None).await;
    assert_eq!(sent.unwrap(), 0);
    crate::portal::forget_ended_links(&db, clock.now()).await;
    assert!(queued_mail(&db, "ada@brightfield.test").await.is_empty());
}

/// The link's token is written in no log, from asking for it to signing out.
#[sqlx::test]
async fn the_token_is_never_logged(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    let logs = Logs::default();
    let link = {
        let _capture = logs.capture();
        ask_link(&portal, "ada@brightfield.test", "en").await;
        let link = queued_link(&db, "ada@brightfield.test").await;
        let clock = portal.state.session_limits.clock();
        let broken = AsyncStubTransport::new_error();
        crate::outbound::deliver_due(&db, &broken, clock, None)
            .await
            .unwrap();
        later(&portal.state, 30);
        let clock = portal.state.session_limits.clock();
        let working = AsyncStubTransport::new_ok();
        crate::outbound::deliver_due(&db, &working, clock, None)
            .await
            .unwrap();
        let (_, cookie, _) = follow(&portal, &link, "en").await;
        let ada = signed_in(&portal.state, &cookie.unwrap());
        assert_eq!(
            ada.call("DELETE", "/api/portal/session", None).await.0,
            StatusCode::OK
        );
        follow(&portal, &link, "en").await;
        link
    };
    let logs = logs.text();
    assert!(logs.contains("could not send"), "the capture works: {logs}");
    assert!(!logs.contains(&token_of(&link)), "{logs}");
}

/// The e-mail is written in the language of the page that asked for it until the requester
/// signs in; from then on in the language the portal speaks to them, which is their browser's
/// at their first sign-in.
#[sqlx::test]
async fn the_e_mail_speaks_the_requester_s_language(db: PgPool) {
    ada(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "it").await;
    let mail = queued_mail(&db, "ada@brightfield.test").await;
    let (subject, text) = &mail[0];
    assert_eq!(subject, "Il tuo link per accedere al portale Help desk");
    assert!(text.starts_with("Ciao Ada Fenwright,"), "{text}");
    assert!(text.contains("entro 15 minuti"), "{text}");

    let (_, _, session) = follow(&portal, &link_in(text), "it").await;
    assert_eq!(session["language"], "it");
    // Following the link took its e-mail out of the queue, had it still been there.
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let mail = queued_mail(&db, "ada@brightfield.test").await;
    assert_eq!(mail[0].0, "Il tuo link per accedere al portale Help desk");
}

/// Asks for a link to `address` in English on a connection from `from` that carries the
/// `X-Forwarded-For` lines `forwarded`, and waits for the link to be sent: the status, the headers
/// and the body of the answer, as they came.
async fn ask_link_from(
    state: &AppState,
    from: &str,
    forwarded: &[&str],
    address: &str,
) -> (StatusCode, axum::http::HeaderMap, axum::body::Bytes) {
    let body = json!({"address": address, "language": "en"});
    let (status, mut headers, bytes) =
        super::post_from(state, from, forwarded, "/api/portal/sign-in-link", body).await;
    state.settle().await;
    // The only header that may differ between two answers that are otherwise the same.
    headers.remove(header::DATE);
    (status, headers, bytes)
}

/// The customer of `requester`, as an agent reads it on their page.
async fn customer_of(agent: &Client, requester: Uuid) -> Uuid {
    let page = agent.get(&format!("/api/requesters/{requester}")).await;
    page["customer"]["id"].as_str().unwrap().parse().unwrap()
}

/// The link last queued for `address`, if any.
async fn last_link(db: &PgPool, address: &str) -> Option<String> {
    queued_mail(db, address)
        .await
        .last()
        .map(|(_, text)| link_in(text))
}

/// How long each slowed request for a link waited, in seconds.
fn slowed(state: &AppState) -> Vec<u64> {
    state
        .sign_in_limits
        .clock()
        .sleeps()
        .iter()
        .map(std::time::Duration::as_secs)
        .collect()
}

/// Oakmont, with the mail domain `oakmont.test` registered by an agent; returns its id and the
/// agent, an Administrator.
async fn oakmont_with_domain(db: &PgPool) -> (Uuid, Client) {
    let oakmont = testing::customer(db, "Oakmont").await;
    let agent = Client::new(db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/domains"),
            Some(json!({"domain": "oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    (oakmont, agent)
}

/// The requesters of `customer` as agents see them: their addresses, and whether they departed,
/// in the order of their addresses.
async fn requesters_of(agent: &Client, customer: Uuid) -> Vec<(Value, bool)> {
    let detail = agent.get(&format!("/api/customers/{customer}")).await;
    let mut requesters: Vec<(Value, bool)> = detail["requester_list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["addresses"].clone(), r["departed"].as_bool().unwrap()))
        .collect();
    requesters.sort_by_key(|(addresses, _)| addresses.to_string());
    requesters
}

/// Marks a requester departed, as an agent who manages customers does.
async fn depart(agent: &Client, requester: impl std::fmt::Display) {
    let (status, body) = agent
        .call("POST", &format!("/api/requesters/{requester}/depart"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// The answer is the same, headers included, for an address of a requester, one of a registered
/// domain, one that leads nowhere, one of a departed requester, and for a request that is slowed
/// or refused: nobody learns from it who is registered, nor that they are being held back.
#[sqlx::test]
async fn the_answer_tells_nothing(db: PgPool) {
    let ada = ada(&db).await;
    let (_, agent) = oakmont_with_domain(&db).await;
    let brightfield = customer_of(&agent, ada).await;
    depart(&agent, ada).await;
    testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let state = AppState::for_tests(&db);

    let expected = ask_link_from(&state, "203.0.113.7", &[], "kim@brightfield.test").await;
    assert_eq!(expected.0, StatusCode::ACCEPTED, "{:?}", expected.2);
    for address in [
        "eli@oakmont.test",
        "nobody@nowhere.test",
        "ada@brightfield.test",
    ] {
        let answer = ask_link_from(&state, "203.0.113.7", &[], address).await;
        assert_eq!(answer, expected, "{address}");
    }
    // Five in all are answered at once, the next four are slowed, and those after are refused.
    for _ in 0..6 {
        let answer = ask_link_from(&state, "203.0.113.7", &[], "kim@brightfield.test").await;
        assert_eq!(answer, expected);
    }
    assert_eq!(slowed(&state), [1, 2, 4, 8]);
    let kept = last_link(&db, "kim@brightfield.test").await;
    let refused = ask_link_from(&state, "203.0.113.7", &[], "kim@brightfield.test").await;
    assert_eq!(refused, expected);
    assert_eq!(last_link(&db, "kim@brightfield.test").await, kept);
}

/// Requests for links are counted as failed sign-ins are, though apart from them, for the address
/// asked for, from any network address, whatever its case: past the limit they are slowed, then
/// refused without a link, until a window has passed since the last one.
#[sqlx::test]
async fn requests_for_links_to_one_address_are_slowed_then_refused(db: PgPool) {
    ada(&db).await;
    let oakmont = testing::customer(&db, "Oakmont").await;
    testing::requester(&db, oakmont, "kim@oakmont.test").await;
    let state = AppState::for_tests(&db);
    for n in 1..=9 {
        let from = format!("203.0.113.{n}");
        let address = if n % 2 == 0 {
            " ADA@brightfield.test"
        } else {
            "ada@brightfield.test"
        };
        ask_link_from(&state, &from, &[], address).await;
    }
    assert_eq!(slowed(&state), [1, 2, 4, 8]);
    let ninth = last_link(&db, "ada@brightfield.test").await;
    assert!(ninth.is_some());

    ask_link_from(&state, "198.51.100.4", &[], "ada@brightfield.test").await;
    assert_eq!(last_link(&db, "ada@brightfield.test").await, ninth);
    // Another address from the same network address is not held back.
    ask_link_from(&state, "198.51.100.4", &[], "kim@oakmont.test").await;
    assert!(last_link(&db, "kim@oakmont.test").await.is_some());

    state
        .sign_in_limits
        .clock()
        .advance(std::time::Duration::from_secs(15 * 60));
    ask_link_from(&state, "198.51.100.4", &[], "ada@brightfield.test").await;
    let after = last_link(&db, "ada@brightfield.test").await;
    assert!(after.is_some());
    assert_ne!(after, ninth);
}

/// Requests for links are counted as failed sign-ins are, though apart from them, from the network
/// address they come from, for any address asked for; an IPv6 client counts by its /64 network, as
/// for agents.
#[sqlx::test]
async fn requests_for_links_from_one_network_address_are_slowed_then_refused(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    for n in 1..=9 {
        let guess = format!("guess{n}@brightfield.test");
        ask_link_from(&state, "203.0.113.7", &[], &guess).await;
    }
    assert_eq!(slowed(&state), [1, 2, 4, 8]);
    ask_link_from(&state, "203.0.113.7", &[], "ada@brightfield.test").await;
    assert_eq!(last_link(&db, "ada@brightfield.test").await, None);
    for n in 1..=9 {
        let guess = format!("try{n}@brightfield.test");
        ask_link_from(&state, &format!("2001:db8:7:1::{n:x}"), &[], &guess).await;
    }
    ask_link_from(&state, "2001:db8:7:1:ffff::1", &[], "ada@brightfield.test").await;
    assert_eq!(last_link(&db, "ada@brightfield.test").await, None);

    ask_link_from(&state, "198.51.100.4", &[], "ada@brightfield.test").await;
    assert!(last_link(&db, "ada@brightfield.test").await.is_some());
}

/// Behind a trusted proxy a request counts under the address the proxy forwards, as an agent's
/// sign-in does; a client cannot pick it by writing the header itself.
#[sqlx::test]
async fn requests_for_links_behind_a_trusted_proxy_count_under_the_forwarded_address(db: PgPool) {
    ada(&db).await;
    let state = AppState {
        trusted_proxies: crate::http::parse_proxies("192.0.2.0/24").unwrap(),
        ..AppState::for_tests(&db)
    };
    for n in 1..=9 {
        let guess = format!("guess{n}@brightfield.test");
        ask_link_from(&state, "192.0.2.10", &["203.0.113.7"], &guess).await;
    }
    // The leftmost entry is whatever the client wrote: it does not get the client out.
    let spoofed = "203.0.113.8, 203.0.113.7";
    ask_link_from(&state, "192.0.2.10", &[spoofed], "ada@brightfield.test").await;
    assert_eq!(last_link(&db, "ada@brightfield.test").await, None);
    ask_link_from(
        &state,
        "192.0.2.10",
        &["203.0.113.8"],
        "ada@brightfield.test",
    )
    .await;
    let sent = last_link(&db, "ada@brightfield.test").await;
    assert!(sent.is_some());

    // From a connection that is no trusted proxy the header is the client's own writing.
    for n in 1..=9 {
        let guess = format!("try{n}@brightfield.test");
        let forwarded = format!("203.0.113.{}", 20 + n);
        ask_link_from(&state, "198.51.100.4", &[&forwarded], &guess).await;
    }
    ask_link_from(
        &state,
        "198.51.100.4",
        &["203.0.113.99"],
        "ada@brightfield.test",
    )
    .await;
    assert_eq!(last_link(&db, "ada@brightfield.test").await, sent);
}

/// Requests for links are counted apart from agents' failed sign-ins, with the same settings: many
/// requests for links to an agent's address, or from the network address the agent signs in from,
/// leave that agent's password sign-in alone, and wrong passwords typed for an address, or from a
/// network address, leave links to that address alone.
#[sqlx::test]
async fn requests_for_links_count_apart_from_an_agent_s_failed_sign_ins(db: PgPool) {
    // Marco, an agent whose password is "pw".
    Client::new(&db).await;
    ada(&db).await;
    let state = AppState::for_tests(&db);
    for n in 1..=9 {
        let from = format!("203.0.113.{n}");
        ask_link_from(&state, &from, &[], "marco@northgate.test").await;
    }
    for n in 1..=9 {
        let guess = format!("guess{n}@brightfield.test");
        ask_link_from(&state, "198.51.100.4", &[], &guess).await;
    }
    assert_eq!(slowed(&state), [1, 2, 4, 8, 1, 2, 4, 8]);
    let right =
        super::sign_in_from(&state, "198.51.100.4", &[], "marco@northgate.test", "pw").await;
    assert_eq!(right.status, StatusCode::NO_CONTENT, "{}", right.body);
    // Answered at once.
    assert_eq!(slowed(&state), [1, 2, 4, 8, 1, 2, 4, 8]);

    for n in 1..=9 {
        let from = format!("203.0.113.{}", 20 + n);
        super::sign_in_from(&state, &from, &[], "ada@brightfield.test", "guess").await;
    }
    for n in 1..=9 {
        let guess = format!("try{n}@northgate.test");
        super::sign_in_from(&state, "192.0.2.9", &[], &guess, "guess").await;
    }
    let held_back = super::sign_in_from(&state, "192.0.2.9", &[], "ada@brightfield.test", "pw");
    super::assert_refused(&held_back.await);
    let before = slowed(&state);
    ask_link_from(&state, "192.0.2.9", &[], "ada@brightfield.test").await;
    assert!(last_link(&db, "ada@brightfield.test").await.is_some());
    // Answered at once.
    assert_eq!(slowed(&state), before);
}

/// An agent's sign-in clears their own failures, not the requests for links to their address; a
/// requester following a link clears nothing.
#[sqlx::test]
async fn an_agent_s_sign_in_clears_only_the_agents_count(db: PgPool) {
    // Marco, an agent whose password is "pw".
    Client::new(&db).await;
    ada(&db).await;
    let state = AppState::for_tests(&db);
    for n in 1..=4 {
        let from = format!("203.0.113.{n}");
        let wrong = super::sign_in_from(&state, &from, &[], "marco@northgate.test", "guess").await;
        assert_eq!(wrong.status, StatusCode::UNAUTHORIZED, "{}", wrong.body);
    }
    for n in 1..=5 {
        let from = format!("198.51.100.{n}");
        ask_link_from(&state, &from, &[], "marco@northgate.test").await;
        ask_link_from(&state, &from, &[], "ada@brightfield.test").await;
    }
    assert_eq!(slowed(&state), [0u64; 0]);
    let right = super::sign_in_from(&state, "192.0.2.1", &[], "marco@northgate.test", "pw").await;
    assert_eq!(right.status, StatusCode::NO_CONTENT, "{}", right.body);
    let link = last_link(&db, "ada@brightfield.test").await.unwrap();
    let portal = Client::anonymous(state.clone());
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);

    // Marco's failures are gone: five more are answered at once.
    for n in 1..=5 {
        let from = format!("203.0.113.{}", 10 + n);
        super::sign_in_from(&state, &from, &[], "marco@northgate.test", "guess").await;
    }
    assert_eq!(slowed(&state), [0u64; 0]);
    // The requests for links are not: the next one for either address waits.
    ask_link_from(&state, "198.51.100.20", &[], "marco@northgate.test").await;
    ask_link_from(&state, "198.51.100.21", &[], "ada@brightfield.test").await;
    assert_eq!(slowed(&state), [1, 1]);
}

/// The links a domain may have within a window, with the default settings.
const LINKS_PER_DOMAIN: u32 = crate::sign_in_limits::DEFAULT_LINKS_PER_DOMAIN;

/// Asks for a link to each of `addresses`, the `n`th from the network address 203.0.113.`n`
/// counted from `first`, so that none is held back for its address or where it comes from: the
/// answers, as they came.
async fn ask_links_from_many(
    state: &AppState,
    first: u32,
    addresses: impl IntoIterator<Item = String>,
) -> Vec<(StatusCode, axum::http::HeaderMap, axum::body::Bytes)> {
    let mut answers = Vec::new();
    for (n, address) in (first..).zip(addresses) {
        let from = format!("203.0.113.{n}");
        answers.push(ask_link_from(state, &from, &[], &address).await);
    }
    answers
}

/// Whoever asks for links to many made-up addresses of a registered domain, from many network
/// addresses, gets only as many sent within a window as the limit per domain allows, so that the
/// customer's mailbox is not flooded. A requester of that domain still gets their link, another
/// domain is not held back, and links to the domain go out again once a window has passed. The
/// answer is the same, at once, over the limit or not.
#[sqlx::test]
async fn links_to_new_addresses_of_a_registered_domain_are_limited_per_domain(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    testing::requester(&db, oakmont, "kim@oakmont.test").await;
    let ashby = testing::customer(&db, "Ashby").await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/customers/{ashby}/domains"),
            Some(json!({"domain": "ashby.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let state = AppState::for_tests(&db);

    let new = |n: u32| format!("new{n}@oakmont.test");
    let within = ask_links_from_many(&state, 1, (1..=LINKS_PER_DOMAIN).map(new)).await;
    let expected = within[0].clone();
    assert_eq!(expected.0, StatusCode::ACCEPTED, "{:?}", expected.2);
    for n in 1..=LINKS_PER_DOMAIN {
        assert!(last_link(&db, &new(n)).await.is_some(), "{}", new(n));
    }
    let over = ask_links_from_many(
        &state,
        LINKS_PER_DOMAIN + 1,
        [
            new(LINKS_PER_DOMAIN + 1),
            "new1+again@oakmont.test".to_owned(),
            "Someone.Else@OAKMONT.test".to_owned(),
        ],
    )
    .await;
    for address in [
        new(LINKS_PER_DOMAIN + 1),
        "new1+again@oakmont.test".to_owned(),
        "someone.else@oakmont.test".to_owned(),
    ] {
        assert_eq!(last_link(&db, &address).await, None, "{address}");
    }
    let others = ask_links_from_many(
        &state,
        LINKS_PER_DOMAIN + 4,
        ["kim@oakmont.test".to_owned(), "new1@ashby.test".to_owned()],
    )
    .await;
    assert!(last_link(&db, "kim@oakmont.test").await.is_some());
    assert!(last_link(&db, "new1@ashby.test").await.is_some());
    for answer in within.iter().chain(&over).chain(&others) {
        assert_eq!(answer, &expected);
    }
    // None waited, over the limit or not.
    assert_eq!(slowed(&state), [0u64; 0]);

    state
        .sign_in_limits
        .clock()
        .advance(std::time::Duration::from_secs(15 * 60));
    ask_links_from_many(&state, 100, ["late@oakmont.test".to_owned()]).await;
    assert!(last_link(&db, "late@oakmont.test").await.is_some());
}

/// A link held back for its domain voids none sent before to the address. An address whose link
/// was followed is a requester's, and from then on not counted for its domain.
#[sqlx::test]
async fn a_link_held_back_for_its_domain_voids_nothing(db: PgPool) {
    oakmont_with_domain(&db).await;
    let state = AppState::for_tests(&db);
    let new = |n: u32| format!("new{n}@oakmont.test");
    ask_links_from_many(&state, 1, (1..=LINKS_PER_DOMAIN).map(new)).await;
    let (first, second) = (
        last_link(&db, &new(1)).await.unwrap(),
        last_link(&db, &new(2)).await.unwrap(),
    );

    ask_links_from_many(&state, 100, [new(1), new(2)]).await;
    assert_eq!(last_link(&db, &new(1)).await, Some(first.clone()));
    let portal = Client::anonymous(state.clone());
    let (status, _, session) = follow(&portal, &first, "en").await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["address"], new(1));
    assert_eq!(follow(&portal, &second, "en").await.0, StatusCode::OK);

    ask_links_from_many(&state, 110, [new(1)]).await;
    let again = last_link(&db, &new(1)).await;
    assert!(again.is_some());
    assert_ne!(again, Some(first));
}

/// A new link for an address voids the ones sent before to that address, or to any other address
/// of the same requester, with their e-mail if still queued: only the latest works.
#[sqlx::test]
async fn a_new_link_voids_the_ones_sent_before(db: PgPool) {
    let ada = ada(&db).await;
    let agent = Client::new(&db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{ada}/addresses"),
            Some(json!({"address": "ada.home@brightfield.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let first = queued_link(&db, "ada@brightfield.test").await;
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let second = queued_link(&db, "ada@brightfield.test").await;
    assert_ne!(first, second);
    ask_link(&portal, "ada.home@brightfield.test", "en").await;
    let third = queued_link(&db, "ada.home@brightfield.test").await;
    assert!(queued_mail(&db, "ada@brightfield.test").await.is_empty());

    for link in [&first, &second] {
        assert_eq!(
            follow(&portal, link, "en").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    let (status, _, session) = follow(&portal, &third, "en").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["address"], "ada.home@brightfield.test");
}

/// An address of nobody whose domain is registered on a customer gets a link; the requester is
/// made only when the link is followed, of that customer with that address, as a first e-mail
/// would make them, and only once.
#[sqlx::test]
async fn an_address_of_a_registered_domain_becomes_a_requester_when_its_link_is_followed(
    db: PgPool,
) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, " Eli@OAKMONT.test", "en").await;
    let mail = queued_mail(&db, "eli@oakmont.test").await;
    assert_eq!(mail.len(), 1);
    assert!(mail[0].1.starts_with("Hello,\n"), "{}", mail[0].1);
    let link = link_in(&mail[0].1);
    assert_eq!(requesters_of(&agent, oakmont).await, []);
    // The loop that delivers the outbox sends it, although it is nobody's yet.
    let transport = AsyncStubTransport::new_ok();
    let clock = portal.state.session_limits.clock();
    let sent = crate::outbound::deliver_due(&db, &transport, clock, None).await;
    assert_eq!(sent.unwrap(), 1);
    let delivered = transport.messages().await;
    let to: Vec<String> = delivered[0]
        .0
        .to()
        .iter()
        .map(ToString::to_string)
        .collect();
    assert_eq!(to, ["eli@oakmont.test"]);

    let (status, cookie, session) = follow(&portal, &link, "it").await;
    assert_eq!(status, StatusCode::OK, "{session}");
    let expected = json!({"name": null, "address": "eli@oakmont.test", "customer": "Oakmont",
                          "language": "it"});
    assert_eq!(session, expected);
    let eli = signed_in(&portal.state, &cookie.unwrap());
    assert_eq!(eli.get("/api/portal/session").await, expected);
    assert_eq!(
        requesters_of(&agent, oakmont).await,
        [(json!(["eli@oakmont.test"]), false)]
    );
    assert_eq!(
        follow(&portal, &link, "en").await.0,
        StatusCode::UNAUTHORIZED
    );

    // From now on the address is the requester's: their next link, in their language, signs
    // them in and makes nobody new.
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let mail = queued_mail(&db, "eli@oakmont.test").await;
    assert!(mail[0].0.starts_with("Il tuo link"), "{}", mail[0].0);
    assert_eq!(
        follow(&portal, &link_in(&mail[0].1), "en").await.0,
        StatusCode::OK
    );
    assert_eq!(requesters_of(&agent, oakmont).await.len(), 1);
}

/// Two requests for a registered domain's address, and the same link followed twice at once, make
/// one requester.
#[sqlx::test]
async fn a_registered_domain_s_address_makes_one_requester(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let first = queued_link(&db, "eli@oakmont.test").await;
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let second = queued_link(&db, "eli@oakmont.test").await;
    assert_eq!(
        follow(&portal, &first, "en").await.0,
        StatusCode::UNAUTHORIZED
    );

    let (one, other) = tokio::join!(
        follow(&portal, &second, "en"),
        follow(&portal, &second, "en")
    );
    let mut statuses = [one.0, other.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::OK, StatusCode::UNAUTHORIZED]);
    assert_eq!(
        requesters_of(&agent, oakmont).await,
        [(json!(["eli@oakmont.test"]), false)]
    );
}

/// Between asking for a link and following it, a first e-mail or an agent may make the address a
/// requester's: following the link signs that requester in, and makes nobody else.
#[sqlx::test]
async fn a_registered_domain_s_link_signs_in_whoever_the_address_has_become(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let link = queued_link(&db, "eli@oakmont.test").await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/requesters"),
            Some(json!({"email": "eli@oakmont.test", "name": "Eli Marsh"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");

    let (status, _, session) = follow(&portal, &link, "en").await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["name"], "Eli Marsh");
    assert_eq!(requesters_of(&agent, oakmont).await.len(), 1);
}

/// A registered domain's address gets no link when it belongs to a departed requester, of the
/// domain's customer or of another, nor when the domain's customer is offboarded; and a link sent
/// does not work once the address has become a departed requester's, the domain is unregistered
/// or its customer offboarded. Nobody is made, nor brought back.
#[sqlx::test]
async fn a_registered_domain_s_address_never_makes_or_brings_back_who_may_not_enter(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let gone = testing::requester(&db, brightfield, "gone@oakmont.test").await;
    let left = testing::requester(&db, oakmont, "left@oakmont.test").await;
    depart(&agent, gone).await;
    depart(&agent, left).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    for address in ["gone@oakmont.test", "left@oakmont.test"] {
        ask_link(&portal, address, "en").await;
        assert!(queued_mail(&db, address).await.is_empty(), "{address}");
    }

    // The address becomes a departed requester's after the link was sent.
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let eli_link = queued_link(&db, "eli@oakmont.test").await;
    let (status, created) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/requesters"),
            Some(json!({"email": "eli@oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    depart(&agent, created["id"].as_str().unwrap()).await;
    assert_eq!(
        follow(&portal, &eli_link, "en").await.0,
        StatusCode::UNAUTHORIZED
    );

    // The domain is unregistered after the link was sent.
    ask_link(&portal, "una@oakmont.test", "en").await;
    let una_link = queued_link(&db, "una@oakmont.test").await;
    let (status, body) = agent
        .call(
            "DELETE",
            &format!("/api/customers/{oakmont}/domains/oakmont.test"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        follow(&portal, &una_link, "en").await.0,
        StatusCode::UNAUTHORIZED
    );

    // The customer is offboarded after the link was sent, and from then on gets none.
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/domains"),
            Some(json!({"domain": "oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    ask_link(&portal, "ola@oakmont.test", "en").await;
    let ola_link = queued_link(&db, "ola@oakmont.test").await;
    let (status, body) = agent
        .call("POST", &format!("/api/customers/{oakmont}/offboard"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        follow(&portal, &ola_link, "en").await.0,
        StatusCode::UNAUTHORIZED
    );
    ask_link(&portal, "ola@oakmont.test", "en").await;
    assert!(queued_mail(&db, "ola@oakmont.test").await.is_empty());

    assert_eq!(
        requesters_of(&agent, oakmont).await,
        [
            (json!(["eli@oakmont.test"]), true),
            (json!(["left@oakmont.test"]), true),
        ]
    );
    assert_eq!(
        requesters_of(&agent, brightfield).await,
        [(json!(["gone@oakmont.test"]), true)]
    );
}

/// Agents see on a requester's page whether and when the requester last signed in to the portal;
/// an agent limited to other customers does not find the requester.
#[sqlx::test]
async fn agents_see_when_a_requester_last_signed_in_to_the_portal(db: PgPool) {
    let ada = ada(&db).await;
    let agent = Client::new(&db).await;
    let page = format!("/api/requesters/{ada}");
    assert_eq!(agent.get(&page).await["portal_signed_in_at"], Value::Null);

    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let link = queued_link(&db, "ada@brightfield.test").await;
    later(&portal.state, 60);
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);
    assert_eq!(
        agent.get(&page).await["portal_signed_in_at"],
        "2026-03-02T09:01:00Z"
    );
    // A link that does not work changes nothing; the next sign-in is the last.
    later(&portal.state, 3600);
    follow(&portal, &link, "en").await;
    assert_eq!(
        agent.get(&page).await["portal_signed_in_at"],
        "2026-03-02T09:01:00Z"
    );
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let link = queued_link(&db, "ada@brightfield.test").await;
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);
    assert_eq!(
        agent.get(&page).await["portal_signed_in_at"],
        "2026-03-02T10:01:00Z"
    );

    let oakmont = testing::customer(&db, "Oakmont").await;
    let limited = super::agent_with(
        &db,
        "rita.b@northgate.test",
        &[],
        &crate::customer_access::CustomerAccess::Only(vec![oakmont]),
    )
    .await;
    assert_eq!(
        limited.call("GET", &page, None).await,
        (
            StatusCode::NOT_FOUND,
            json!({"error": "Requester not found."})
        )
    );
}

/// Merging keeps the later of the two requesters' last sign-ins to the portal.
#[sqlx::test]
async fn a_merge_keeps_the_last_sign_in_of_either(db: PgPool) {
    let ada = ada(&db).await;
    let agent = Client::new(&db).await;
    let brightfield = customer_of(&agent, ada).await;
    let twin = testing::requester(&db, brightfield, "a.fenwright@brightfield.test").await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "a.fenwright@brightfield.test", "en").await;
    let link = queued_link(&db, "a.fenwright@brightfield.test").await;
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);

    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{ada}/merge"),
            Some(json!({"requester_id": twin})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(
        agent.get(&format!("/api/requesters/{ada}")).await["portal_signed_in_at"],
        "2026-03-02T09:00:00Z"
    );
}

/// An address longer than e-mail allows, at a registered domain or not, is answered and counted as
/// any other request, and gets nothing.
#[sqlx::test]
async fn an_overlong_address_is_answered_and_counted_as_any_other(db: PgPool) {
    oakmont_with_domain(&db).await;
    let state = AppState::for_tests(&db);
    let expected = ask_link_from(&state, "203.0.113.7", &[], "nobody@nowhere.test").await;
    let local = "e".repeat(8000);
    let logs = Logs::default();
    for domain in ["oakmont.test", "nowhere.test"] {
        let overlong = format!("{local}@{domain}");
        for _ in 0..4 {
            let _capture = logs.capture();
            let answer = ask_link_from(&state, "203.0.113.7", &[], &overlong).await;
            assert_eq!(answer, expected, "{domain}");
        }
        assert!(queued_mail(&db, &overlong).await.is_empty());
    }
    // Nine counted from the address: the next one is held back.
    assert_eq!(slowed(&state), [1, 2, 4, 8]);
    // Nothing failed on the way, the database's index included.
    let logs = logs.text();
    assert!(!logs.contains("failed"), "{logs}");
}

/// The answer does not wait for the link: an e-mail of an earlier link being sent, which holds its
/// row in the queue, holds back the new link but not the answer.
#[sqlx::test]
async fn the_answer_does_not_wait_for_the_link(db: PgPool) {
    ada(&db).await;
    let state = AppState::for_tests(&db);
    ask_link_from(&state, "203.0.113.7", &[], "ada@brightfield.test").await;
    let first = last_link(&db, "ada@brightfield.test").await;
    // The outbox holds the e-mail's row while it sends it.
    let mut sending = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM portal_sign_in_mail FOR UPDATE")
        .execute(&mut *sending)
        .await
        .unwrap();

    let body = json!({"address": "ada@brightfield.test", "language": "en"});
    let asked = super::post_from(&state, "203.0.113.7", &[], "/api/portal/sign-in-link", body);
    // Only a failing test waits: the answer of a passing one comes at once.
    let (status, _, _) = tokio::time::timeout(std::time::Duration::from_secs(30), asked)
        .await
        .expect("the answer waited for the e-mail being sent");
    assert_eq!(status, StatusCode::ACCEPTED);
    sending.commit().await.unwrap();
    state.settle().await;
    let second = last_link(&db, "ada@brightfield.test").await;
    assert!(second.is_some());
    assert_ne!(second, first);
}

/// Requests for two of a requester's addresses at once take their turn: only the last link works.
#[sqlx::test]
async fn links_asked_at_once_for_two_addresses_of_a_requester_leave_one_working(db: PgPool) {
    let ada = ada(&db).await;
    let agent = Client::new(&db).await;
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{ada}/addresses"),
            Some(json!({"address": "ada.home@brightfield.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let state = AppState::for_tests(&db);
    // Holding Ada's row stops each link where it is stored, so that both are on their way at once.
    let mut holding = db.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE")
        .bind(ada)
        .execute(&mut *holding)
        .await
        .unwrap();
    let uri = "/api/portal/sign-in-link";
    for (from, address) in [
        ("203.0.113.7", "ada@brightfield.test"),
        ("198.51.100.4", "ada.home@brightfield.test"),
    ] {
        let body = json!({"address": address, "language": "en"});
        let (status, _, _) = super::post_from(&state, from, &[], uri, body).await;
        assert_eq!(status, StatusCode::ACCEPTED);
    }
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let waiting = loop {
        let waiting: Vec<(String, String)> = sqlx::query_as(
            "SELECT wait_event, query FROM pg_stat_activity
             WHERE datname = current_database() AND backend_type = 'client backend'
               AND wait_event_type = 'Lock'",
        )
        .fetch_all(&db)
        .await
        .unwrap();
        if waiting.len() == 2 {
            break waiting;
        }
        assert!(
            std::time::Instant::now() < until,
            "the links never got on their way"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    };
    holding.commit().await.unwrap();
    state.settle().await;

    let mut links = Vec::new();
    for address in ["ada@brightfield.test", "ada.home@brightfield.test"] {
        links.extend(last_link(&db, address).await);
    }
    assert_eq!(links.len(), 1, "{links:?}, waiting were {waiting:?}");
}

/// A link sent to an address of nobody is voided once the address has become a requester's and
/// the requester asks for a link to another of their addresses.
#[sqlx::test]
async fn a_new_link_voids_one_sent_to_an_address_before_it_became_the_requester_s(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let portal = Client::anonymous(AppState::for_tests(&db));
    ask_link(&portal, "eli@oakmont.test", "en").await;
    let before = queued_link(&db, "eli@oakmont.test").await;
    let (status, created) = agent
        .call(
            "POST",
            &format!("/api/customers/{oakmont}/requesters"),
            Some(json!({"email": "eli@oakmont.test", "name": "Eli Marsh"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let eli = created["id"].as_str().unwrap();
    let (status, body) = agent
        .call(
            "POST",
            &format!("/api/requesters/{eli}/addresses"),
            Some(json!({"address": "e.marsh@oakmont.test"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    ask_link(&portal, "e.marsh@oakmont.test", "en").await;
    let after = queued_link(&db, "e.marsh@oakmont.test").await;
    assert_eq!(
        follow(&portal, &before, "en").await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, _, session) = follow(&portal, &after, "en").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(session["name"], "Eli Marsh");
}

/// Does as an agent who manages customers, expecting it done.
async fn as_agent(agent: &Client, method: &str, uri: &str, body: Option<Value>) -> Value {
    let (status, answer) = agent.call(method, uri, body).await;
    assert!(status.is_success(), "{method} {uri}: {status} {answer}");
    answer
}

/// Gives Ada the address `ada@home.test` too; the address's place in the API.
async fn give_ada_a_home_address(agent: &Client, ada: Uuid) -> String {
    let addresses = format!("/api/requesters/{ada}/addresses");
    let new = json!({"address": "ada@home.test"});
    as_agent(agent, "POST", &addresses, Some(new)).await;
    format!("{addresses}/ada@home.test")
}

/// Removing an address voids the link sent to it, with its e-mail still queued: the link stays
/// void even once the address is the requester's again. Links to other people stay.
#[sqlx::test]
async fn removing_an_address_voids_the_link_sent_to_it(db: PgPool) {
    let (brightfield, ada) = brightfield_with_ada(&db).await;
    testing::requester(&db, brightfield, "kim@brightfield.test").await;
    let agent = Client::new(&db).await;
    let home = give_ada_a_home_address(&agent, ada).await;
    let state = AppState::for_tests(&db);
    let link = link_for(&state, "ada@home.test").await;
    let kim_s = link_for(&state, "kim@brightfield.test").await;

    as_agent(&agent, "DELETE", &home, None).await;
    assert!(queued_mail(&db, "ada@home.test").await.is_empty());
    give_ada_a_home_address(&agent, ada).await;
    let portal = Client::anonymous(state);
    let (status, cookie, body) = follow(&portal, &link, "en").await;
    assert_eq!((status, body), signed_out());
    assert_eq!(cookie, None);
    assert_eq!(follow(&portal, &kim_s, "en").await.0, StatusCode::OK);
}

/// A link sent to an address when it was nobody's is void too once the address, a requester's
/// since, leaves them: removed, passed to the requester they became at another customer, or passed
/// by a merge.
#[sqlx::test]
async fn a_link_sent_before_an_address_was_the_requester_s_is_void_once_it_leaves_them(db: PgPool) {
    let (oakmont, agent) = oakmont_with_domain(&db).await;
    let ada = ada(&db).await;
    let olga = testing::requester(&db, oakmont, "olga@oakmont.test").await;
    let state = AppState::for_tests(&db);
    let mut links = Vec::new();
    for address in ["eli@oakmont.test", "ivo@oakmont.test", "mia@oakmont.test"] {
        links.push((address, link_for(&state, address).await));
    }

    let olga_s = format!("/api/requesters/{olga}/addresses");
    let new = json!({"address": "mia@oakmont.test"});
    as_agent(&agent, "POST", &olga_s, Some(new)).await;
    as_agent(
        &agent,
        "DELETE",
        &format!("{olga_s}/mia@oakmont.test"),
        None,
    )
    .await;

    let eli = testing::requester(&db, oakmont, "eli@oakmont.test").await;
    depart(&agent, eli).await;
    let passed = json!({"address": "eli@oakmont.test"});
    let uri = format!("/api/requesters/{ada}/addresses");
    as_agent(&agent, "POST", &uri, Some(passed)).await;

    let ivo = testing::requester(&db, oakmont, "ivo@oakmont.test").await;
    let uri = format!("/api/requesters/{olga}/merge");
    as_agent(&agent, "POST", &uri, Some(json!({"requester_id": ivo}))).await;

    let portal = Client::anonymous(state);
    for (address, link) in links {
        let (status, _, body) = follow(&portal, &link, "en").await;
        assert_eq!((status, body), signed_out(), "{address}");
    }
}

/// An address removed while a link to it is being followed: whichever of the two comes first, the
/// other waits for it, and no session is left. The requester's other sessions stay.
#[sqlx::test]
async fn an_address_removed_while_its_link_is_followed_leaves_no_session(db: PgPool) {
    // Waits on locks: it fails rather than hang when they do not go as planned.
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        remove_an_address_while_its_link_is_followed(db),
    )
    .await
    .expect("the sign-in and the removal did not end in time");
}

async fn remove_an_address_while_its_link_is_followed(db: PgPool) {
    let ada = ada(&db).await;
    let other = Client::requester(&db, "ada@brightfield.test").await;
    let marco = Arc::new(Client::new(&db).await);
    let state = AppState::for_tests(&db);
    for followed_first in [true, false] {
        let agent = marco.clone();
        let home = give_ada_a_home_address(&agent, ada).await;
        let link = link_for(&state, "ada@home.test").await;
        // Ada held, the sign-in waits for her once it has her customer, and the removal for the
        // sign-in; the address held, the removal waits for it once it has both, and the sign-in
        // for the removal.
        let mut holding = db.begin().await.unwrap();
        let held = if followed_first {
            sqlx::query("SELECT 1 FROM requesters WHERE id = $1 FOR UPDATE").bind(ada)
        } else {
            sqlx::query(
                "SELECT 1 FROM requester_addresses WHERE address = 'ada@home.test' FOR UPDATE",
            )
        };
        held.execute(&mut *holding).await.unwrap();
        let follow_it = {
            let state = state.clone();
            async move { follow(&Client::anonymous(state), &link, "en").await }
        };
        let remove_it = async move { agent.call("DELETE", &home, None).await };
        let (following, removing) = if followed_first {
            let following = tokio::spawn(follow_it);
            assert!(testing::statements_wait_for_locks(&db, 1).await);
            (following, tokio::spawn(remove_it))
        } else {
            let removing = tokio::spawn(remove_it);
            assert!(testing::statements_wait_for_locks(&db, 1).await);
            (tokio::spawn(follow_it), removing)
        };
        assert!(
            testing::statements_wait_for_locks(&db, 2).await,
            "neither waited for the other (followed first: {followed_first})"
        );
        holding.commit().await.unwrap();

        let (removed, why) = removing.await.unwrap();
        assert_eq!(removed, StatusCode::NO_CONTENT, "{why}");
        let (status, cookie, body) = following.await.unwrap();
        // Followed first, the removal ends the session once the sign-in has opened it, before or
        // after the sign-in reads it back for its answer: either the cookie it set is signed out,
        // or it set none. Followed after, the link is refused.
        match cookie {
            Some(cookie) if followed_first => {
                assert_eq!(status, StatusCode::OK, "{body}");
                assert_eq!(
                    signed_in(&state, &cookie)
                        .call("GET", "/api/portal/session", None)
                        .await,
                    signed_out()
                );
            }
            cookie => {
                assert_eq!((status, body), signed_out());
                assert_eq!(cookie, None);
            }
        }
        assert_eq!(
            other.get("/api/portal/session").await["address"],
            "ada@brightfield.test"
        );
    }
}

/// An address removed while a link to it is being sent: whichever comes first, the other waits for
/// it, neither fails, and no link is left that works, not even once the address is the requester's
/// again.
#[sqlx::test]
async fn an_address_removed_while_a_link_to_it_is_sent_leaves_no_link(db: PgPool) {
    tokio::time::timeout(
        std::time::Duration::from_secs(60),
        remove_an_address_while_a_link_to_it_is_sent(db),
    )
    .await
    .expect("the link and the removal did not end in time");
}

async fn remove_an_address_while_a_link_to_it_is_sent(db: PgPool) {
    let ada = ada(&db).await;
    let marco = Arc::new(Client::new(&db).await);
    for sent_first in [true, false] {
        let agent = marco.clone();
        let home = give_ada_a_home_address(&agent, ada).await;
        let portal = Client::anonymous(AppState::for_tests(&db));
        let before = link_for(&portal.state, "ada@home.test").await;
        // The link sent before held, the new one waits to void it once it has Ada, and the removal
        // for the new one; the address held, the removal waits for it once it has Ada, and the new
        // link for the removal.
        let mut holding = db.begin().await.unwrap();
        sqlx::query(if sent_first {
            "SELECT 1 FROM portal_sign_in_links WHERE address = 'ada@home.test' FOR UPDATE"
        } else {
            "SELECT 1 FROM requester_addresses WHERE address = 'ada@home.test' FOR UPDATE"
        })
        .execute(&mut *holding)
        .await
        .unwrap();
        let ask = async || {
            let new = json!({"address": "ada@home.test", "language": "en"});
            // Answered before the link is on its way.
            portal
                .call("POST", "/api/portal/sign-in-link", Some(new))
                .await
        };
        let remove = {
            let home = home.clone();
            async move { agent.call("DELETE", &home, None).await }
        };
        let removing = if sent_first {
            assert_eq!(ask().await.0, StatusCode::ACCEPTED);
            assert!(testing::statements_wait_for_locks(&db, 1).await);
            tokio::spawn(remove)
        } else {
            let removing = tokio::spawn(remove);
            assert!(testing::statements_wait_for_locks(&db, 1).await);
            assert_eq!(ask().await.0, StatusCode::ACCEPTED);
            removing
        };
        assert!(
            testing::statements_wait_for_locks(&db, 2).await,
            "neither waited for the other (sent first: {sent_first})"
        );
        holding.commit().await.unwrap();

        let (removed, why) = removing.await.unwrap();
        assert_eq!(removed, StatusCode::NO_CONTENT, "{why}");
        portal.state.settle().await;
        assert!(
            queued_mail(&db, "ada@home.test").await.is_empty(),
            "sent first: {sent_first}"
        );
        give_ada_a_home_address(&marco, ada).await;
        let (status, _, body) = follow(&portal, &before, "en").await;
        assert_eq!((status, body), signed_out());
        as_agent(&marco, "DELETE", &home, None).await;
    }
}

/// The core of `state` with an identity provider for requesters, which these tests never ask.
fn with_a_provider(state: AppState) -> AppState {
    super::portal_identity_provider::with_provider(
        state,
        "https://login.example.com/realms/customers",
    )
}

/// The ways the portal's sign-in page offers.
async fn sign_in_options(portal: &Client) -> Value {
    portal.get("/api/portal/session/options").await
}

/// With the e-mail link switched off and an identity provider for requesters configured, the
/// sign-in page offers only the provider; asking for a link is refused, saying so, and sends
/// nothing; a link sent before opens nothing, and the sessions opened with one end, while those
/// opened through the provider stay. Switched back on, links work again.
#[sqlx::test]
async fn with_the_e_mail_link_off_requesters_sign_in_through_the_provider_only(db: PgPool) {
    ada(&db).await;
    let state = with_a_provider(AppState::for_tests(&db));
    let portal = Client::anonymous(state.clone());
    assert_eq!(
        sign_in_options(&portal).await,
        json!({"email_link": true, "identity_provider": {"label": "Brightfield Accounts"}})
    );
    let followed = link_for(&state, "ada@brightfield.test").await;
    let (_, cookie, _) = follow(&portal, &followed, "en").await;
    let by_link = signed_in(&state, &cookie.unwrap());
    let pending = link_for(&state, "ada@brightfield.test").await;
    let through_provider = super::portal_identity_provider::ada_through(&state).await;

    assert_eq!(crate::email_link::switch_off(&db, true).await.unwrap(), 1);
    assert_eq!(
        sign_in_options(&portal).await,
        json!({"email_link": false, "identity_provider": {"label": "Brightfield Accounts"}})
    );
    let (status, body) = ask_link(&portal, "ada@brightfield.test", "en").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["code"], "sign_in_links_off");
    assert!(queued_mail(&db, "ada@brightfield.test").await.is_empty());
    assert_eq!(
        follow(&portal, &pending, "en").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        by_link.call("GET", "/api/portal/session", None).await,
        signed_out()
    );
    assert_eq!(
        through_provider.get("/api/portal/session").await["address"],
        "ada@brightfield.test"
    );

    crate::email_link::switch_on(&db).await.unwrap();
    assert_eq!(sign_in_options(&portal).await["email_link"], true);
    let link = link_for(&state, "ada@brightfield.test").await;
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);
}

/// A link the core was still sending when the e-mail link was switched off opens nothing.
#[sqlx::test]
async fn a_link_sent_as_the_e_mail_link_goes_off_opens_nothing(db: PgPool) {
    ada(&db).await;
    crate::email_link::switch_off(&db, true).await.unwrap();
    // Asked from a core that did not see the switch yet: no provider there, so links go out.
    let late = AppState::for_tests(&db);
    let link = link_for(&late, "ada@brightfield.test").await;
    let portal = Client::anonymous(with_a_provider(late));
    assert_eq!(
        follow(&portal, &link, "en").await.0,
        StatusCode::UNAUTHORIZED
    );
}

/// With the e-mail link switched off but no identity provider for requesters configured any more,
/// requesters sign in with links all the same, so that they always have a way in; the switch
/// stays off, for when a provider is configured again.
#[sqlx::test]
async fn without_a_provider_the_e_mail_link_works_though_switched_off(db: PgPool) {
    ada(&db).await;
    crate::email_link::switch_off(&db, true).await.unwrap();
    let state = AppState::for_tests(&db);
    let portal = Client::anonymous(state.clone());
    assert_eq!(
        sign_in_options(&portal).await,
        json!({"email_link": true, "identity_provider": null})
    );
    let (status, body) = ask_link(&portal, "ada@brightfield.test", "en").await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let link = queued_link(&db, "ada@brightfield.test").await;
    assert_eq!(follow(&portal, &link, "en").await.0, StatusCode::OK);

    let with = Client::anonymous(with_a_provider(state));
    assert_eq!(sign_in_options(&with).await["email_link"], false);
}
