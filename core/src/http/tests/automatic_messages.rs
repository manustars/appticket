//! Messages a mail system writes by itself, such as an out-of-office reply (docs/domain-rules.md,
//! "Incoming messages"): recognised by their headers and marked, they join the ticket they
//! answer without changing it, and open none. Read by the mail reader from a scripted mail server,
//! and seen through the API and the portal. The mail the core itself writes, the portal's sign-in
//! link, says that it is automatic.

use axum::http::StatusCode;
use lettre::transport::stub::AsyncStubTransport;
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::inbound_mail_limits::{ScriptedServer, read_once};
use super::{Client, agent_with};
use crate::customer_access::CustomerAccess;
use crate::roles::Permission;
use crate::testing;

/// What an out-of-office reply says of itself.
const OUT_OF_OFFICE: &str = "Auto-Submitted: auto-replied\r\n";

/// The headers of a delivery report, which many mail systems mark as automatic too.
const DELIVERY_REPORT: &str = "Auto-Submitted: auto-replied\r\nMIME-Version: 1.0\r\n\
    Content-Type: multipart/report; report-type=delivery-status; boundary=\"parts\"\r\n";

/// Ada's addresses: the one she writes from, and her second.
const ADA: &str = "ada@brightfield.test";
const ADA_AT_HOME: &str = "ada@home.test";

/// The help desk's mailbox, whose messages the mail reader reads as they come.
struct Mailbox {
    db: PgPool,
    messages: Vec<String>,
    max_message_bytes: u64,
}

impl Mailbox {
    fn new(db: &PgPool) -> Mailbox {
        Mailbox {
            db: db.clone(),
            messages: Vec::new(),
            max_message_bytes: 64 * 1024,
        }
    }

    /// `raw` arrives, and the core reads the mailbox.
    async fn receives_raw(&mut self, raw: String) {
        self.messages.push(raw);
        let server = ScriptedServer::start(self.messages.clone(), None).await;
        let mut config = server.mailbox();
        config.max_message_bytes = self.max_message_bytes;
        assert_eq!(read_once(&self.db, config).await.last_error, None);
    }

    /// An e-mail from `from` with the lines `headers` arrives, answering the message `answers`
    /// when given; its Message-ID, without angle brackets.
    async fn receives(&mut self, from: &str, headers: &str, answers: Option<&str>) -> String {
        let id = format!("{}@mail.test", Uuid::new_v4());
        let answers = answers.map_or(String::new(), |id| format!("In-Reply-To: <{id}>\r\n"));
        self.receives_raw(format!(
            "From: {from}\r\nMessage-ID: <{id}>\r\n{answers}Subject: Printer jams\r\n{headers}\r\n\
             It jams.\r\n"
        ))
        .await;
        id
    }
}

/// Brightfield, its domain registered, with Ada, who has two addresses; an agent, and Ada in the
/// portal.
struct Desk {
    agent: Client,
    portal: Client,
    mailbox: Mailbox,
    brightfield: Uuid,
}

impl Desk {
    async fn new(db: &PgPool) -> Desk {
        let brightfield = testing::customer(db, "Brightfield").await;
        crate::customers::add_domain(db, brightfield, "brightfield.test", &CustomerAccess::All)
            .await
            .unwrap();
        let ada = testing::requester(db, brightfield, ADA).await;
        crate::requesters::add_address(db, ada, ADA_AT_HOME, &CustomerAccess::All)
            .await
            .unwrap();
        Desk {
            agent: Client::new(db).await,
            portal: Client::requester(db, ADA).await,
            mailbox: Mailbox::new(db),
            brightfield,
        }
    }

    /// Ada's e-mail opens a ticket: its number, and the e-mail's Message-ID.
    async fn ticket_of_ada(&mut self) -> (i64, String) {
        let id = self.mailbox.receives(ADA, "", None).await;
        let tickets = self.agent.get("/api/tickets").await;
        (tickets[0]["number"].as_i64().unwrap(), id)
    }

    async fn ticket(&self, number: i64) -> Value {
        self.agent.get(&format!("/api/tickets/{number}")).await
    }

    async fn does(&self, method: &str, uri: &str, body: Value, expected: StatusCode) -> Value {
        let (status, answer) = self.agent.call(method, uri, Some(body)).await;
        assert_eq!(status, expected, "{method} {uri}: {answer}");
        answer
    }

    async fn move_to(&self, number: i64, state: &str) {
        let uri = format!("/api/tickets/{number}/state");
        let body = json!({ "state": state });
        self.does("PUT", &uri, body, StatusCode::NO_CONTENT).await;
    }

    /// An agent's reply on the ticket, as the outbox sends it.
    async fn reply(&self, number: i64) -> String {
        let uri = format!("/api/tickets/{number}/replies");
        let body = json!({"body": "Restart it."});
        self.does("POST", &uri, body, StatusCode::ACCEPTED).await;
        let mut sent = sent(&self.mailbox.db, &self.agent).await;
        assert_eq!(sent.len(), 1, "{sent:?}");
        sent.remove(0)
    }

    /// The messages in the inbox, each as sender and whether it is marked as automatic.
    async fn inbox(&self) -> Vec<(String, bool)> {
        let inbox = self.agent.get("/api/inbox").await;
        let entry = |m: &Value| {
            let from = m["from_address"].as_str().unwrap().to_owned();
            (from, m["automatic"].as_bool().unwrap())
        };
        inbox.as_array().unwrap().iter().map(entry).collect()
    }
}

/// Every e-mail the outbox sends now, as it leaves.
async fn sent(db: &PgPool, client: &Client) -> Vec<String> {
    let transport = AsyncStubTransport::new_ok();
    let clock = client.state.session_limits.clock();
    crate::outbound::deliver_due(db, &transport, clock, None)
        .await
        .unwrap();
    let messages = transport.messages().await;
    messages.into_iter().map(|(_, raw)| raw).collect()
}

/// Takes the list `name` out of `ticket`: its messages, each with whether it is automatic.
fn take_marks(ticket: &mut Value, name: &str) -> Vec<bool> {
    let entries = ticket.as_object_mut().unwrap().remove(name).unwrap();
    let entries = entries.as_array().unwrap();
    entries
        .iter()
        .map(|entry| entry["automatic"].as_bool().unwrap())
        .collect()
}

/// An automatic reply joins its ticket, marked, and changes nothing else in any state: not the
/// state, when it last changed, its place in the lists, nor the address replies go to, which stays
/// the one Ada wrote from although her out-of-office reply comes from her other one. An agent's
/// next reply answers what she wrote. Her own words then reopen the ticket as ever.
#[sqlx::test]
async fn an_automatic_reply_joins_its_ticket_and_changes_nothing_else(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (number, first) = desk.ticket_of_ada().await;
    let in_portal = format!("/api/portal/tickets/{number}");
    let mut marks = vec![false];
    for state in ["open", "waiting", "resolved"] {
        desk.move_to(number, state).await;
        // Changed last, so that it is the first in every list.
        desk.mailbox.receives(ADA, "", None).await;
        let lists = async |desk: &Desk| {
            let agents = desk.agent.get("/api/tickets").await;
            (agents, desk.portal.get("/api/portal/tickets").await)
        };
        let mut before = desk.ticket(number).await;
        let mut portal_before = desk.portal.get(&in_portal).await;
        let lists_before = lists(&desk).await;
        assert_eq!(take_marks(&mut before, "timeline"), marks);
        assert_eq!(take_marks(&mut portal_before, "conversation"), marks);
        assert_eq!(before["requester"]["reply_to"], ADA);
        let changes = testing::state_changes(&db).await;

        desk.mailbox
            .receives(ADA_AT_HOME, OUT_OF_OFFICE, Some(&first))
            .await;

        marks.push(true);
        let mut after = desk.ticket(number).await;
        let mut portal_after = desk.portal.get(&in_portal).await;
        assert_eq!(take_marks(&mut after, "timeline"), marks);
        assert_eq!(take_marks(&mut portal_after, "conversation"), marks);
        assert_eq!(after, before);
        assert_eq!(portal_after, portal_before);
        assert_eq!(lists(&desk).await, lists_before);
        assert_eq!(testing::state_changes(&db).await, changes);
    }
    assert_eq!(desk.inbox().await, []);

    let reply = desk.reply(number).await;
    assert!(reply.contains(&format!("To: {ADA}\r\n")), "{reply}");
    let answers = format!("In-Reply-To: <{first}>\r\n");
    assert!(reply.contains(&answers), "{reply}");

    desk.move_to(number, "resolved").await;
    desk.mailbox.receives(ADA_AT_HOME, "", Some(&first)).await;
    let ticket = desk.ticket(number).await;
    assert_eq!(ticket["state"], "open");
    assert_eq!(ticket["requester"]["reply_to"], ADA_AT_HOME);
}

/// However many automatic replies a ticket gets, an agent's reply answers what its requester
/// wrote.
#[sqlx::test]
async fn many_automatic_replies_do_not_hide_what_the_requester_wrote(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (number, first) = desk.ticket_of_ada().await;
    for _ in 0..25 {
        desk.mailbox
            .receives(ADA, OUT_OF_OFFICE, Some(&first))
            .await;
    }
    let reply = desk.reply(number).await;
    let answers = format!("In-Reply-To: <{first}>\r\n");
    assert!(reply.contains(&answers), "{reply}");
}

/// On a ticket its requester has not written on, an agent's reply goes on from the last one sent,
/// not from the automatic reply it got.
#[sqlx::test]
async fn a_reply_goes_on_from_the_last_one_sent_not_from_its_automatic_reply(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let ticket = json!({"customer_id": desk.brightfield, "title": "New laptop",
        "requester_email": ADA});
    let opened = desk
        .does("POST", "/api/tickets", ticket, StatusCode::CREATED)
        .await;
    let number = opened["number"].as_i64().unwrap();
    let uri = format!("/api/tickets/{number}/replies");
    let body = json!({"body": "It is ready.", "to": ADA});
    desk.does("POST", &uri, body, StatusCode::ACCEPTED).await;
    let first = sent(&db, &desk.agent).await.remove(0);
    let message_id = |raw: &str| {
        let id = raw.lines().find_map(|l| l.strip_prefix("Message-ID: <"));
        id.unwrap().trim_end_matches('>').to_owned()
    };
    let first = message_id(&first);
    desk.mailbox
        .receives(ADA_AT_HOME, OUT_OF_OFFICE, Some(&first))
        .await;

    let requester = &desk.ticket(number).await["requester"];
    assert_eq!(requester["reply_to"], Value::Null);
    assert_eq!(requester["last_picked"], ADA);
    let second = desk.reply(number).await;
    assert!(second.contains(&format!("To: {ADA}\r\n")), "{second}");
    let answers = format!("In-Reply-To: <{first}>\r\n");
    assert!(second.contains(&answers), "{second}");
}

/// An automatic message that answers no ticket, or a closed one, waits in the inbox, marked,
/// whether it comes from a requester's address, a customer's domain or anyone: it opens no ticket
/// and registers no requester.
#[sqlx::test]
async fn an_automatic_message_answering_no_ticket_waits_in_the_inbox(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (closed, first) = desk.ticket_of_ada().await;
    desk.move_to(closed, "closed").await;
    let customer = format!("/api/customers/{}", desk.brightfield);
    let tickets = desk.agent.get("/api/tickets").await;
    let known = desk.agent.get(&customer).await;
    assert!(known.to_string().contains(ADA), "{known}");

    let new = "new.person@brightfield.test";
    let nobody = "someone@elsewhere.test";
    for (from, answers) in [
        (ADA, None),
        (new, None),
        (nobody, None),
        (ADA, Some(first.as_str())),
    ] {
        desk.mailbox.receives(from, OUT_OF_OFFICE, answers).await;
    }

    let marked = |from: &str| (from.to_owned(), true);
    assert_eq!(
        desk.inbox().await,
        [marked(ADA), marked(new), marked(nobody), marked(ADA)]
    );
    assert_eq!(desk.agent.get("/api/tickets").await, tickets);
    assert_eq!(desk.agent.get(&customer).await, known);
    let inbox = desk.agent.get("/api/inbox").await;
    assert_eq!(inbox[0]["answers_closed"], Value::Null);
    assert_eq!(inbox[3]["answers_closed"]["number"], closed);
    let whole = format!("/api/inbox/{}", inbox[0]["id"].as_str().unwrap());
    assert_eq!(desk.agent.get(&whole).await["automatic"], true);
}

/// Agents sort an automatic message as any other: they open a ticket from it, which registers its
/// sender and is replied to in its thread, attach it to a ticket, which reopens as their change,
/// or discard it. It stays marked on its ticket.
#[sqlx::test]
async fn agents_sort_an_automatic_message_as_any_other(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (number, _) = desk.ticket_of_ada().await;
    desk.move_to(number, "resolved").await;
    let new = "new.person@brightfield.test";
    let opening = desk.mailbox.receives(new, OUT_OF_OFFICE, None).await;
    for _ in 0..2 {
        desk.mailbox.receives(ADA, OUT_OF_OFFICE, None).await;
    }
    let inbox = desk.agent.get("/api/inbox").await;
    let uri = |i: usize, what: &str| {
        let id = inbox[i]["id"].as_str().unwrap();
        format!("/api/inbox/{id}/{what}")
    };

    let customer = json!({"customer_id": desk.brightfield});
    let opened = desk
        .does("POST", &uri(0, "ticket"), customer, StatusCode::CREATED)
        .await["number"]
        .as_i64()
        .unwrap();
    let mut ticket = desk.ticket(opened).await;
    assert_eq!(ticket["requester"]["email"], new);
    assert_eq!(take_marks(&mut ticket, "timeline"), [true]);
    let reply = desk.reply(opened).await;
    assert!(reply.contains(&format!("To: {new}\r\n")), "{reply}");
    let answers = format!("In-Reply-To: <{opening}>\r\n");
    assert!(reply.contains(&answers), "{reply}");

    let to = json!({"ticket_number": number});
    desk.does("POST", &uri(1, "attach"), to, StatusCode::NO_CONTENT)
        .await;
    let mut ticket = desk.ticket(number).await;
    assert_eq!(ticket["state"], "open");
    assert_eq!(ticket["requester"]["reply_to"], ADA);
    assert_eq!(take_marks(&mut ticket, "timeline"), [false, true]);

    desk.does(
        "POST",
        &uri(2, "discard"),
        json!({}),
        StatusCode::NO_CONTENT,
    )
    .await;
    assert_eq!(desk.inbox().await, []);
}

/// An agent limited to a customer reads the mark on its tickets; the automatic messages waiting in
/// the inbox, its requesters' included, are for agents with access to all customers.
#[sqlx::test]
async fn a_limited_agent_reads_the_mark_on_tickets_and_not_the_ones_waiting(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (number, first) = desk.ticket_of_ada().await;
    for answers in [Some(first.as_str()), None] {
        desk.mailbox.receives(ADA, OUT_OF_OFFICE, answers).await;
    }
    let only = CustomerAccess::Only(vec![desk.brightfield]);
    let limited = agent_with(&db, "lia@northgate.test", &[Permission::SortInbox], &only).await;
    let mut ticket = limited.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(take_marks(&mut ticket, "timeline"), [false, true]);
    assert_eq!(limited.get("/api/inbox").await, json!([]));
    assert_eq!(desk.inbox().await, [(ADA.to_owned(), true)]);
}

/// Which headers make a message automatic: Auto-Submitted with any value but `no`, whatever its
/// case, comments and parameters, and without one the values of Precedence that mail systems give
/// what they write by themselves. A mailing list's is a person's message.
#[sqlx::test]
async fn a_message_is_automatic_when_its_headers_say_so(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let cases = [
        ("", false),
        ("Auto-Submitted: auto-replied\r\n", true),
        ("Auto-Submitted: auto-generated\r\n", true),
        ("Auto-Submitted: auto-notified; owner=\"a;b\"\r\n", true),
        ("auto-submitted: AUTO-REPLIED (away (until May))\r\n", true),
        (
            "Auto-Submitted:\r\n (away; no \\) reply)\r\n auto-replied\r\n",
            true,
        ),
        ("Auto-Submitted: something-new\r\n", true),
        ("Auto-Submitted: no\r\n", false),
        ("Auto-Submitted: (a person) No; since=2026\r\n", false),
        ("Auto-Submitted:\r\n", false),
        ("Auto-Submitted: (unfinished\r\n", false),
        // A person's own word on it comes before the older header.
        ("Auto-Submitted: no\r\nPrecedence: bulk\r\n", false),
        ("Auto-Submitted:\r\nPrecedence: bulk\r\n", true),
        // Said twice, once as automatic: some system wrote it.
        (
            "Auto-Submitted: no\r\nAuto-Submitted: auto-replied\r\n",
            true,
        ),
        (
            "Auto-Submitted: auto-replied\r\nAuto-Submitted: no\r\n",
            true,
        ),
        ("Precedence: auto_reply\r\n", true),
        ("Precedence: Bulk\r\n", true),
        ("Precedence: junk\r\n", true),
        ("Precedence: list\r\n", false),
        ("Precedence: first-class\r\n", false),
        ("X-Auto-Response-Suppress: All\r\n", false),
    ];
    for (headers, _) in cases {
        desk.mailbox
            .receives("someone@elsewhere.test", headers, None)
            .await;
    }
    let inbox = desk.inbox().await;
    assert_eq!(inbox.len(), cases.len());
    for ((headers, automatic), (_, marked)) in cases.iter().zip(inbox) {
        assert_eq!(marked, *automatic, "{headers:?}");
    }
}

/// A message without those headers, one that says it is not automatic, and a delivery report, by
/// its content type, are treated as they always were: they reopen the ticket they answer and open
/// one for a requester, unmarked.
#[sqlx::test]
async fn any_other_message_and_a_delivery_report_are_treated_as_before(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let report_in_capitals = DELIVERY_REPORT
        .replace("multipart/report", "Multipart/Report")
        .replace("delivery-status", "Delivery-Status");
    for headers in [
        "",
        "Auto-Submitted: no\r\n",
        DELIVERY_REPORT,
        &report_in_capitals,
    ] {
        let (number, first) = desk.ticket_of_ada().await;
        desk.move_to(number, "resolved").await;
        let from = "MAILER-DAEMON@mail.test";
        desk.mailbox.receives(from, headers, Some(&first)).await;
        let mut ticket = desk.ticket(number).await;
        assert_eq!(ticket["state"], "open", "{headers:?}");
        assert_eq!(take_marks(&mut ticket, "timeline"), [false, false]);

        let count = desk.agent.get("/api/tickets").await;
        let count = count.as_array().unwrap().len();
        desk.mailbox.receives(ADA, headers, None).await;
        let tickets = desk.agent.get("/api/tickets").await;
        assert_eq!(tickets.as_array().unwrap().len(), count + 1, "{headers:?}");
        assert_eq!(desk.inbox().await, []);
    }

    // Another report, such as the receipt of a message that was read, is an automatic message.
    let receipt = DELIVERY_REPORT.replace("delivery-status", "disposition-notification");
    desk.mailbox.receives(ADA, &receipt, None).await;
    assert_eq!(desk.inbox().await, [(ADA.to_owned(), true)]);
}

/// The headers say so of a message over the size limit too, of which nothing else is read, a
/// delivery report included, and of one without a usable sender, whole or not.
#[sqlx::test]
async fn a_message_kept_by_its_headers_or_without_a_sender_is_marked_too(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let (number, first) = desk.ticket_of_ada().await;
    desk.move_to(number, "resolved").await;
    desk.mailbox.max_message_bytes = 2048;
    let padding = "x".repeat(4096);
    let large = |from: &str, headers: &str| {
        let id = Uuid::new_v4();
        format!("From: {from}\r\nMessage-ID: <{id}@mail.test>\r\n{headers}\r\n{padding}")
    };
    let no_sender = "<@brightfield.test>";
    let answer = format!("In-Reply-To: <{first}>\r\n{OUT_OF_OFFICE}");
    desk.mailbox.receives_raw(large(ADA, &answer)).await;
    let mut ticket = desk.ticket(number).await;
    assert_eq!(ticket["state"], "resolved");
    assert_eq!(take_marks(&mut ticket, "timeline"), [false, true]);

    let from_ada = large(ADA, OUT_OF_OFFICE);
    desk.mailbox.receives_raw(from_ada).await;
    let without_sender = large(no_sender, OUT_OF_OFFICE);
    desk.mailbox.receives_raw(without_sender).await;
    desk.mailbox.receives(no_sender, OUT_OF_OFFICE, None).await;
    desk.mailbox.receives(no_sender, "", None).await;
    let unreadable = |automatic| ("(unreadable)".to_owned(), automatic);
    assert_eq!(
        desk.inbox().await,
        [
            (ADA.to_owned(), true),
            unreadable(true),
            unreadable(true),
            unreadable(false),
        ]
    );

    let report = format!("In-Reply-To: <{first}>\r\n{DELIVERY_REPORT}");
    desk.mailbox.receives_raw(large(ADA, &report)).await;
    let mut ticket = desk.ticket(number).await;
    assert_eq!(ticket["state"], "open");
    assert_eq!(take_marks(&mut ticket, "timeline"), [false, true, false]);
}

/// The event of a received message says whether it is automatic, on a ticket and in the inbox;
/// one written in the portal never is.
#[sqlx::test]
async fn add_ons_hear_whether_a_message_is_automatic(db: PgPool) {
    use hd_addon_sdk::{Envelope, Event};
    let events = [crate::addons::MESSAGE_RECEIVED.into()];
    crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &events, &[])
        .await
        .unwrap();
    let mut desk = Desk::new(&db).await;
    let (number, first) = desk.ticket_of_ada().await;
    for answers in [Some(first.as_str()), None] {
        desk.mailbox.receives(ADA, OUT_OF_OFFICE, answers).await;
    }
    let uri = format!("/api/portal/tickets/{number}/messages");
    let body = json!({"body": "It still jams."});
    let (status, answer) = desk.portal.call("POST", &uri, Some(body)).await;
    assert!(status.is_success(), "{status}: {answer}");

    let data: Vec<Value> = sqlx::query_scalar("SELECT data FROM events ORDER BY created_at")
        .fetch_all(&db)
        .await
        .unwrap();
    let heard: Vec<(Option<i64>, bool)> = data
        .into_iter()
        .map(|data| {
            let envelope = json!({"id": Uuid::nil(), "kind": "message.received",
                "created_at": "2026-11-21T09:00:00Z", "data": data});
            let envelope: Envelope = serde_json::from_value(envelope).unwrap();
            match envelope.event().unwrap() {
                Event::MessageReceived(m) => (m.ticket_number, m.automatic),
                other => panic!("{other:?}"),
            }
        })
        .collect();
    let on_ticket = Some(number);
    assert_eq!(
        heard,
        [
            (on_ticket, false),
            (on_ticket, true),
            (None, true),
            (on_ticket, false)
        ]
    );
}

/// The e-mail with the link to sign in to the portal says that it is automatic, so that other
/// systems do not answer it. What an agent writes, a reply, an announcement or the message sent as
/// a parent's children are resolved, does not.
#[sqlx::test]
async fn only_the_mail_the_core_writes_by_itself_says_it_is_automatic(db: PgPool) {
    let mut desk = Desk::new(&db).await;
    let ask = json!({"address": ADA, "language": "en"});
    let anonymous = Client::anonymous(super::AppState::for_tests(&db));
    let (status, answer) = anonymous
        .call("POST", "/api/portal/sign-in-link", Some(ask))
        .await;
    assert!(status.is_success(), "{status}: {answer}");
    anonymous.state.settle().await;
    let link = sent(&db, &anonymous).await;
    assert_eq!(link.len(), 1);
    let automatic = "\r\nAuto-Submitted: auto-generated\r\n";
    assert!(link[0].contains(automatic), "{}", link[0]);

    let (child, _) = desk.ticket_of_ada().await;
    let mut written = vec![desk.reply(child).await];
    let own = testing::help_desk(&db).await;
    let parent = testing::ticket(&db, own, None, "outage@northgate.test").await;
    crate::parents::attach(&db, child, parent).await.unwrap();
    let ada: Uuid = desk.ticket(child).await["requester"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    crate::key_requesters::mark(&db, ada, Some(ADA))
        .await
        .unwrap();
    for (what, expected) in [
        ("announcements", StatusCode::CREATED),
        ("resolve-children", StatusCode::OK),
    ] {
        let uri = format!("/api/tickets/{parent}/{what}");
        let body = json!({"body": "The mail is back."});
        desk.does("POST", &uri, body, expected).await;
        let mut messages = sent(&db, &desk.agent).await;
        assert_eq!(messages.len(), 1, "{what}: {messages:?}");
        written.append(&mut messages);
    }
    for message in written {
        assert!(!message.contains("Auto-Submitted"), "{message}");
    }
}

/// The upgrade leaves the messages already stored unmarked, whatever their headers say, on a
/// ticket and in the inbox, and replies go where they went.
#[sqlx::test(migrations = false)]
async fn the_upgrade_marks_no_message_already_stored(db: PgPool) {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == "automatic messages")
        .unwrap()
        .version;
    migrator.run_to(this - 1, &db).await.unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, ADA).await;
    let number = testing::ticket(&db, brightfield, Some(ada), "1@brightfield.test").await;
    testing::message_from(&db, number, ADA).await;
    testing::inbox_message(&db, ADA).await;
    sqlx::query("UPDATE messages SET raw = $1")
        .bind(format!("From: {ADA}\r\n{OUT_OF_OFFICE}\r\nAway.").into_bytes())
        .execute(&db)
        .await
        .unwrap();

    migrator.run(&db).await.unwrap();
    let agent = Client::new(&db).await;
    let mut ticket = agent.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["requester"]["reply_to"], ADA);
    assert_eq!(take_marks(&mut ticket, "timeline"), [false, false]);
    let inbox = agent.get("/api/inbox").await;
    assert_eq!(inbox[0]["automatic"], false);
}
