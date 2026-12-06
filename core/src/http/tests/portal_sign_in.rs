//! Requesters sign in to the portal with a link sent by e-mail to one of their addresses, valid
//! for 15 minutes and once (docs/domain-rules.md, "Portal"; ADR 0017).

use axum::http::{StatusCode, header};
use lettre::transport::stub::AsyncStubTransport;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, Logs};
use crate::http::AppState;
use crate::testing;

/// Ada Fenwright, a requester of Brightfield with the address `ada@brightfield.test`.
async fn ada(db: &PgPool) -> Uuid {
    let brightfield = testing::customer(db, "Brightfield").await;
    let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
    sqlx::query("UPDATE requesters SET name = 'Ada Fenwright' WHERE id = $1")
        .bind(ada)
        .execute(db)
        .await
        .unwrap();
    ada
}

/// Asks for a link to `address` from a portal page in `language`.
async fn ask_link(portal: &Client, address: &str, language: &str) -> (StatusCode, Value) {
    portal
        .call(
            "POST",
            "/api/portal/sign-in-link",
            Some(json!({"address": address, "language": language})),
        )
        .await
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
    ask_link(&portal, "ada@brightfield.test", "en").await;
    let mail = queued_mail(&db, "ada@brightfield.test").await;
    let (first, second) = (link_in(&mail[0].1), link_in(&mail[1].1));

    later(&portal.state, 15 * 60 - 1);
    assert_eq!(follow(&portal, &first, "en").await.0, StatusCode::OK);
    later(&portal.state, 1);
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
            StatusCode::NO_CONTENT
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
