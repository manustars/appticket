//! The limits on inbound mail: a message over HD_MAIL_MAX_MESSAGE_BYTES is kept without its body
//! being fetched, a text over 1 MiB is kept cut, as are a long subject and sender name, the inbox
//! lists previews, and a mail server that stops answering is given up. The mail server is a scripted
//! one that records what it is asked; the test mail server (GreenMail) reads the same at the end.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;

use super::Client;
use crate::customer_access::CustomerAccess;
use crate::imap::{self, MailboxConfig, Timeouts};
use crate::mail_status::{Activity, MailStatus, Tracker};
use crate::testing;

const MIB: usize = 1024 * 1024;

/// The most the core asks for of a large message's headers.
const HEADER_CAP: usize = 256 * 1024;

/// A limit of time that runs out in a test, long enough for a busy machine not to trip it where
/// the server answers.
const SHORT: Duration = Duration::from_secs(2);

/// One that does not.
const PATIENT: Duration = Duration::from_secs(20);

/// A message from `from` whose body is `body`.
fn message(from: &str, id: &str, subject: &str, body: &str) -> String {
    format!("From: {from}\r\nMessage-ID: <{id}>\r\nSubject: {subject}\r\n\r\n{body}")
}

/// Stores a message whose body is `body`, as the mail reader does with one it read whole.
async fn received(db: &PgPool, from: &str, body: &str) {
    let raw = format!(
        "From: {from}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: 8bit\r\n\r\n{body}"
    );
    let mut tx = db.begin().await.unwrap();
    crate::mail::store(&mut tx, &crate::clock::Clock::system(), 1, raw.as_bytes())
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// The only message in the inbox: its entry in the list, and the message read alone.
async fn only_message(api: &Client) -> (Value, Value) {
    let inbox = api.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 1, "{inbox}");
    let id = inbox[0]["id"].as_str().unwrap();
    let whole = api.get(&format!("/api/inbox/{id}")).await;
    (inbox[0].clone(), whole)
}

/// The list gives at most the first 300 characters of a text, counted as characters, and says
/// whether there is more; the message alone gives the whole text besides the same fields.
#[sqlx::test]
async fn the_inbox_lists_previews_and_a_message_alone_has_its_whole_text(db: PgPool) {
    let api = Client::new(&db).await;
    let exactly = "à".repeat(300);
    let longer = format!("{exactly}è");
    for (text, is_cut) in [("It jams.", false), (&exactly, false), (&longer, true)] {
        let id = testing::inbox_message(&db, "someone@elsewhere.test").await;
        sqlx::query("UPDATE messages SET body_text = $2 WHERE id = $1")
            .bind(id)
            .bind(text)
            .execute(&db)
            .await
            .unwrap();
        let (listed, whole) = only_message(&api).await;
        let preview = if is_cut { exactly.as_str() } else { text };
        assert_eq!(listed["preview"], preview);
        assert_eq!(listed["preview_is_cut"], is_cut);
        assert!(listed.get("body_text").is_none(), "{listed}");
        let mut expected = listed;
        expected["body_text"] = json!(text);
        assert_eq!(whole, expected);
        let (status, _) = api
            .call("POST", &format!("/api/inbox/{id}/discard"), None)
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
}

/// A text of 1 MiB is kept whole; a longer one is cut at a character boundary, so that with the
/// last line, which says so, it is at most 1 MiB, in the inbox and in the event to add-ons alike.
#[sqlx::test]
async fn a_text_over_1_mib_is_kept_cut_and_says_so(db: PgPool) {
    let api = Client::new(&db).await;
    crate::addons::register(
        &db,
        "assistant",
        "http://127.0.0.1:9",
        &[crate::addons::MESSAGE_RECEIVED.into()],
        &[],
    )
    .await
    .unwrap();
    let whole_text = "a".repeat(MIB);
    // Two bytes each, after one of one byte: no even number of bytes ends between two characters.
    let too_long = format!("a{}", "è".repeat(MIB / 2));
    for (body, is_cut) in [(&whole_text, false), (&too_long, true)] {
        let content = format!("{body}\r\n");
        let content = if is_cut { content.as_str() } else { body };
        received(&db, "someone@elsewhere.test", content).await;

        let (_, message) = only_message(&api).await;
        let text = message["body_text"].as_str().unwrap();
        if is_cut {
            let (kept, last_line) = text.rsplit_once('\n').unwrap();
            assert_eq!(
                last_line,
                "[The text was cut here: at most 1 MiB of a message's text is kept.]"
            );
            assert!(body.starts_with(kept));
            assert!((MIB - 1..=MIB).contains(&text.len()), "{}", text.len());
        } else {
            assert!(text == body.as_str(), "{} bytes", text.len());
        }
        let sent: String = sqlx::query_scalar(
            "SELECT data->>'body_text' FROM events WHERE data->>'message_id' = $1",
        )
        .bind(message["id"].as_str().unwrap())
        .fetch_one(&db)
        .await
        .unwrap();
        assert!(sent == text, "the event carries another text");
        let discard = format!("/api/inbox/{}/discard", message["id"].as_str().unwrap());
        assert_eq!(
            api.call("POST", &discard, None).await.0,
            StatusCode::NO_CONTENT
        );
    }
}

/// The event of a message with the longest text kept, whatever its characters, is one an add-on
/// built on the SDK takes.
#[sqlx::test]
async fn an_add_on_takes_the_event_of_the_longest_text(db: PgPool) {
    use hd_addon_sdk::{Verifier, events::Envelope, server::events_router};
    let taken = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let addon = crate::addons::register(
        &db,
        "assistant",
        &url,
        &[crate::addons::MESSAGE_RECEIVED.into()],
        &[],
    )
    .await
    .unwrap();
    let events = taken.clone();
    let app = events_router(
        Verifier::new(addon.event_secret.clone()),
        move |envelope: Envelope| {
            events.lock().unwrap().push(envelope.id);
            async { Ok(()) }
        },
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    // A control character takes six bytes in JSON, the most any does.
    received(&db, "someone@elsewhere.test", &"\u{1}".repeat(2 * MIB)).await;
    let client = crate::addons::http_client().unwrap();
    assert_eq!(
        crate::addons::deliver_due(&db, &client).await.unwrap(),
        1,
        "not taken"
    );
    assert_eq!(taken.lock().unwrap().len(), 1);
}

/// What the scripted mail server does at one of its commands instead of answering it.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Fault {
    /// Greets, and stops answering at a command.
    SilentAt(&'static str),
    /// Keeps saying that it is there, and never answers.
    BusyAt(&'static str),
    /// Gives the message in pieces, with a pause after each.
    Slow { pause: Duration },
    /// Lists the message and has nothing more of it.
    Gone { uid: usize },
    /// Refuses a fetch of the message that asks for `items`, with a reason.
    Refuses {
        uid: usize,
        items: &'static str,
        why: &'static str,
    },
    /// Answers a fetch of the message whole with NIL.
    Nil { uid: usize },
    /// Lists the message without its size.
    Unsized { uid: usize },
}

/// A mail server on this machine whose mailbox holds `messages`, with UIDs from 1; it records the
/// commands it is given.
pub(super) struct ScriptedServer {
    port: u16,
    commands: Arc<Mutex<Vec<String>>>,
}

impl ScriptedServer {
    pub(super) async fn start(messages: Vec<String>, fault: Option<Fault>) -> ScriptedServer {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let recorded = commands.clone();
        let messages = Arc::new(messages);
        tokio::spawn(async move {
            loop {
                let (client, _) = listener.accept().await.unwrap();
                let (messages, recorded) = (messages.clone(), recorded.clone());
                // An error is the reader hanging up.
                tokio::spawn(async move { serve(client, &messages, fault, &recorded).await });
            }
        });
        ScriptedServer { port, commands }
    }

    pub(super) fn mailbox(&self) -> MailboxConfig {
        let url = format!("imap://helpdesk:helpdesk@127.0.0.1:{}/INBOX", self.port);
        let mut config = MailboxConfig::from_url(&url, None).unwrap();
        config.import_existing = true;
        config
    }

    /// The `UID FETCH` commands it was given, without their tags.
    fn fetches(&self) -> Vec<String> {
        let commands = self.commands.lock().unwrap();
        commands
            .iter()
            .filter_map(|c| c.strip_prefix("UID FETCH "))
            .map(str::to_owned)
            .collect()
    }
}

async fn serve(
    client: TcpStream,
    messages: &[String],
    fault: Option<Fault>,
    recorded: &Mutex<Vec<String>>,
) -> std::io::Result<()> {
    let mut client = BufReader::new(client);
    client.write_all(b"* OK ready\r\n").await?;
    let mut line = String::new();
    while client.read_line(&mut line).await? > 0 {
        let (tag, command) = line.trim_end().split_once(' ').unwrap();
        recorded.lock().unwrap().push(command.to_owned());
        match fault {
            Some(Fault::SilentAt(at)) if command.starts_with(at) => std::future::pending().await,
            Some(Fault::BusyAt(at)) if command.starts_with(at) => loop {
                client.write_all(b"* OK still here\r\n").await?;
                tokio::time::sleep(Duration::from_millis(10)).await;
            },
            _ => {}
        }
        if command.starts_with("SELECT") {
            let next = messages.len() + 1;
            let state = format!("* OK [UIDVALIDITY 7] ok\r\n* OK [UIDNEXT {next}] ok\r\n");
            client.write_all(state.as_bytes()).await?;
        } else if let Some(query) = command.strip_prefix("UID FETCH ") {
            let (uids, items) = query.split_once(' ').unwrap();
            if let Some(first) = uids.strip_suffix(":*") {
                let first: usize = first.parse().unwrap();
                // As a real server: the newest is listed even when it is below the first asked for.
                for uid in first.min(messages.len()).max(1)..=messages.len() {
                    let size = messages[uid - 1].len();
                    let size = match fault {
                        Some(Fault::Unsized { uid: other }) if other == uid => String::new(),
                        _ => format!(" RFC822.SIZE {size}"),
                    };
                    let listed = format!("* {uid} FETCH (UID {uid}{size})\r\n");
                    client.write_all(listed.as_bytes()).await?;
                }
            } else {
                let uid: usize = uids.parse().unwrap();
                let raw = &messages[uid - 1];
                let whole = items.contains("BODY.PEEK[]");
                match fault {
                    Some(Fault::Refuses {
                        uid: refused,
                        items: part,
                        why,
                    }) if refused == uid && items.contains(part) => {
                        let refusal = format!("{tag} NO {why}\r\n");
                        client.write_all(refusal.as_bytes()).await?;
                        line.clear();
                        continue;
                    }
                    _ => {}
                }
                if whole && fault == Some(Fault::Nil { uid }) {
                    let nil = format!("* {uid} FETCH (UID {uid} BODY[] NIL)\r\n");
                    client.write_all(nil.as_bytes()).await?;
                } else if fault != Some(Fault::Gone { uid }) {
                    let headers = raw.split_inclusive("\r\n\r\n").next().unwrap();
                    let (section, data) = if whole {
                        ("BODY[]", raw.as_str())
                    } else {
                        ("BODY[HEADER]<0>", &headers[..headers.len().min(HEADER_CAP)])
                    };
                    let start =
                        format!("* {uid} FETCH (UID {uid} {section} {{{}}}\r\n", data.len());
                    client.write_all(start.as_bytes()).await?;
                    match fault {
                        Some(Fault::Slow { pause }) => {
                            for piece in data.as_bytes().chunks(data.len().div_ceil(10)) {
                                client.write_all(piece).await?;
                                tokio::time::sleep(pause).await;
                            }
                        }
                        _ => client.write_all(data.as_bytes()).await?,
                    }
                    client.write_all(b")\r\n").await?;
                }
            }
        }
        client
            .write_all(format!("{tag} OK done\r\n").as_bytes())
            .await?;
        line.clear();
    }
    Ok(())
}

/// Reads the mailbox once, as the core does at every interval: what an agent who views the state
/// of the mail is shown of it.
pub(super) async fn read_once(db: &PgPool, config: MailboxConfig) -> Activity {
    let tracker = Tracker::new("mail".into(), vec![config.password.clone()]);
    let interval = Duration::from_secs(3600);
    let clock = crate::clock::Clock::system();
    let reader = tokio::spawn(imap::poll(
        db.clone(),
        config,
        interval,
        tracker.clone(),
        clock,
    ));
    let read = async {
        loop {
            let activity = tracker.snapshot();
            if activity.last_success_at.is_some() || activity.last_error.is_some() {
                return activity;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let activity = tokio::time::timeout(Duration::from_secs(30), read)
        .await
        .expect("the mailbox was not read");
    reader.abort();
    activity
}

/// The messages in the inbox as (sender, subject, text), each text read with its message alone.
async fn inbox_texts(api: &Client) -> Vec<(String, String, String)> {
    let mut texts = Vec::new();
    for listed in api.get("/api/inbox").await.as_array().unwrap() {
        let whole = api
            .get(&format!("/api/inbox/{}", listed["id"].as_str().unwrap()))
            .await;
        let field = |name: &str| whole[name].as_str().unwrap().trim_end().to_owned();
        texts.push((field("from_address"), field("subject"), field("body_text")));
    }
    texts
}

fn entry(from: &str, subject: &str, text: &str) -> (String, String, String) {
    (from.into(), subject.into(), text.into())
}

const TOO_LARGE: &str = "[This message was too large to read (3.0 KiB). Only its headers \
                         were kept.]";

/// A message of 3 KiB from `from`.
fn large(from: &str, id: &str, subject: &str, reply_to: Option<&str>) -> String {
    let reply_to = reply_to.map_or(String::new(), |id| format!("In-Reply-To: <{id}>\r\n"));
    let headers = message(from, id, subject, "").replacen("\r\n", &format!("\r\n{reply_to}"), 1);
    format!("{headers}{}", "x".repeat(3 * 1024 - headers.len()))
}

/// Of a message over the limit only the size and the start of the headers are asked for; it is
/// kept with its sender, its subject and what it was, and the messages around it are read whole.
/// One of exactly the limit is within it. The next read starts after the last.
#[sqlx::test]
async fn a_message_over_the_limit_is_kept_without_its_body_being_fetched(db: PgPool) {
    let api = Client::new(&db).await;
    let sender = "someone@elsewhere.test";
    let at_limit = message(sender, "2@elsewhere.test", "At the limit", "");
    let at_limit = format!("{at_limit}{}", "y".repeat(2048 - at_limit.len()));
    let server = ScriptedServer::start(
        vec![
            message(sender, "1@elsewhere.test", "Before", "It jams."),
            at_limit.clone(),
            large(sender, "3@elsewhere.test", "Holiday photos", None),
            message(sender, "4@elsewhere.test", "After", "It still jams."),
        ],
        None,
    )
    .await;
    let mut config = server.mailbox();
    config.max_message_bytes = 2048;
    let activity = read_once(&db, config.clone()).await;
    assert_eq!(activity.last_error, None);
    let (_, body) = at_limit.split_once("\r\n\r\n").unwrap();
    assert_eq!(
        inbox_texts(&api).await,
        [
            entry(sender, "Before", "It jams."),
            entry(sender, "At the limit", body),
            entry(sender, "Holiday photos", TOO_LARGE),
            entry(sender, "After", "It still jams."),
        ]
    );
    assert_eq!(
        server.fetches(),
        [
            "1:* (UID RFC822.SIZE)",
            "1 (UID BODY.PEEK[])",
            "2 (UID BODY.PEEK[])",
            "3 (UID BODY.PEEK[HEADER]<0.262144>)",
            "4 (UID BODY.PEEK[])",
        ]
    );
    read_once(&db, config).await;
    assert_eq!(server.fetches()[5..], ["5:* (UID RFC822.SIZE)"]);
}

/// A message over the limit is routed by its sender and headers as any other: a known sender's
/// opens a ticket, an answer joins its ticket. One without a usable sender waits in the inbox and
/// says what it was too.
#[sqlx::test]
async fn a_message_over_the_limit_is_routed_as_any_other(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    crate::customers::add_domain(&db, brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    let ada = "Ada Ferrini <ada@brightfield.test>";
    let server = ScriptedServer::start(
        vec![
            large(ada, "1@brightfield.test", "Scans", None),
            large(
                ada,
                "2@brightfield.test",
                "Re: Scans",
                Some("1@brightfield.test"),
            ),
            large("<@brightfield.test>", "3@brightfield.test", "Scans", None),
        ],
        None,
    )
    .await;
    let mut config = server.mailbox();
    config.max_message_bytes = 2048;
    assert_eq!(read_once(&db, config).await.last_error, None);

    let tickets = api.get("/api/tickets").await;
    assert_eq!(tickets.as_array().unwrap().len(), 1, "{tickets}");
    assert_eq!(tickets[0]["title"], "Scans");
    let ticket = api
        .get(&format!("/api/tickets/{}", tickets[0]["number"]))
        .await;
    let texts: Vec<&Value> = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| &m["body_text"])
        .collect();
    assert_eq!(texts, [TOO_LARGE, TOO_LARGE]);
    assert_eq!(
        inbox_texts(&api).await,
        [entry("(unreadable)", "(unreadable message)", TOO_LARGE)]
    );
}

/// A message from `name` at `address` with the lines of `headers` besides, and a body of
/// `body_bytes`.
fn with_headers(name: &str, address: &str, id: &str, headers: &str, body_bytes: usize) -> String {
    let start = format!("From: {name} <{address}>\r\nMessage-ID: <{id}>\r\n{headers}\r\n");
    format!("{start}{}", "x".repeat(body_bytes))
}

/// `text` as encoded words of five characters each, on a line of their own.
fn encoded_words(text: &str) -> String {
    let characters: Vec<char> = text.chars().collect();
    let words: Vec<String> = characters
        .chunks(5)
        .map(|word| {
            let word: String = word.iter().collect();
            let bytes: String = word.bytes().map(|b| format!("={b:02X}")).collect();
            format!("=?utf-8?Q?{bytes}?=")
        })
        .collect();
    words.join("\r\n ")
}

/// The subject and the sender's name of the events of received messages, in the order they came.
async fn events_received(db: &PgPool) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT data->>'subject', data->>'from_name' FROM events
         WHERE kind = 'message.received' ORDER BY created_at",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

/// A subject of 500 characters and a sender's name of 200 are kept whole, counted as characters
/// once decoded; longer ones are cut within an encoded word, with the ellipsis as the last of as
/// many characters. So are those of a message over the size limit, whose headers alone are read.
/// The inbox and the event to add-ons give the kept ones.
#[sqlx::test]
async fn a_long_subject_and_sender_s_name_are_kept_cut_in_the_inbox(db: PgPool) {
    let api = Client::new(&db).await;
    let events = [crate::addons::MESSAGE_RECEIVED.into()];
    crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &events, &[])
        .await
        .unwrap();
    // Two, three and four bytes each, so that a limit in bytes would show.
    let mail = |character: &str, subject_chars: usize, name_chars: usize, body_bytes: usize| {
        let subject = encoded_words(&character.repeat(subject_chars));
        let name = encoded_words(&character.repeat(name_chars));
        let headers = format!("Subject: {subject}\r\n");
        let id = format!("{}@elsewhere.test", Uuid::new_v4());
        with_headers(&name, "someone@elsewhere.test", &id, &headers, body_bytes)
    };
    let server = ScriptedServer::start(
        vec![
            mail("è", 500, 200, 10),
            mail("語", 501, 201, 10),
            mail("😀", 5000, 5000, 200 * 1024),
        ],
        None,
    )
    .await;
    let mut config = server.mailbox();
    config.max_message_bytes = 100 * 1024;
    assert_eq!(read_once(&db, config).await.last_error, None);

    let kept = [
        ("è".repeat(500), "è".repeat(200)),
        (
            format!("{}…", "語".repeat(499)),
            format!("{}…", "語".repeat(199)),
        ),
        (
            format!("{}…", "😀".repeat(499)),
            format!("{}…", "😀".repeat(199)),
        ),
    ];
    let inbox = api.get("/api/inbox").await;
    assert_eq!(inbox.as_array().unwrap().len(), 3, "{inbox}");
    for (listed, (subject, name)) in inbox.as_array().unwrap().iter().zip(&kept) {
        let whole = api
            .get(&format!("/api/inbox/{}", listed["id"].as_str().unwrap()))
            .await;
        for message in [listed, &whole] {
            assert_eq!(message["subject"], *subject);
            assert_eq!(message["from_name"], *name);
        }
    }
    let large = inbox[2]["preview"].as_str().unwrap();
    assert!(large.contains("was too large to read"), "{large}");
    assert_eq!(events_received(&db).await, kept);
}

/// A ticket opened from a message, by its sender or by an agent from the inbox, has the kept
/// subject as its title, and the requester registered with it the kept name.
#[sqlx::test]
async fn a_ticket_opened_from_a_message_has_the_kept_subject_and_name(db: PgPool) {
    let api = Client::new(&db).await;
    let events = [crate::addons::MESSAGE_RECEIVED.into()];
    crate::addons::register(&db, "assistant", "http://127.0.0.1:9", &events, &[])
        .await
        .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    crate::customers::add_domain(&db, brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    let headers = format!("Subject: {}\r\n", "s".repeat(600));
    let name = "n".repeat(300);
    let server = ScriptedServer::start(
        vec![
            with_headers(
                &name,
                "ada@brightfield.test",
                "1@brightfield.test",
                &headers,
                10,
            ),
            with_headers(
                &name,
                "someone@elsewhere.test",
                "2@elsewhere.test",
                &headers,
                10,
            ),
        ],
        None,
    )
    .await;
    assert_eq!(read_once(&db, server.mailbox()).await.last_error, None);
    let (listed, _) = only_message(&api).await;
    let (status, _) = api
        .call(
            "POST",
            &format!("/api/inbox/{}/ticket", listed["id"].as_str().unwrap()),
            Some(json!({"customer_id": brightfield})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let subject = format!("{}…", "s".repeat(499));
    let name = format!("{}…", "n".repeat(199));
    let tickets = api.get("/api/tickets").await;
    assert_eq!(tickets.as_array().unwrap().len(), 2, "{tickets}");
    for listed in tickets.as_array().unwrap() {
        assert_eq!(listed["title"], subject);
        let ticket = api.get(&format!("/api/tickets/{}", listed["number"])).await;
        assert_eq!(ticket["title"], subject);
        assert_eq!(ticket["requester"]["name"], name);
        assert_eq!(ticket["timeline"][0]["subject"], subject);
        assert_eq!(ticket["timeline"][0]["from_name"], name);
    }
    let kept = (subject, name);
    assert_eq!(events_received(&db).await, [kept.clone(), kept]);
}

/// The Message-ID of the message that the answers below name, as a header writes it.
const OURS: &str = "<1@brightfield.test>";

/// An In-Reply-To that names our message second.
const IN_REPLY_TO: &str =
    "In-Reply-To: <other-1@elsewhere.test> <1@brightfield.test> <other-2@elsewhere.test>\r\n";

/// References of 151 messages, ours the last but `after`.
fn references_with_ours_before(after: usize) -> String {
    let mut ids: Vec<String> = (0..150)
        .map(|n| format!("<other-{n}@elsewhere.test>"))
        .collect();
    ids.insert(150 - after, OURS.to_owned());
    format!("References: {}\r\n", ids.join("\r\n "))
}

/// An answer from `address` with `subject`, the lines of `thread` that say what it answers, and a
/// body of `body_bytes`.
fn answer(address: &str, subject: &str, thread: &str, body_bytes: usize) -> String {
    let headers = format!("Subject: {subject}\r\n{thread}");
    let id = format!("{}@mail.test", Uuid::new_v4());
    with_headers("Ada Ferrini", address, &id, &headers, body_bytes)
}

/// Of a long References the last 100 are read, and In-Reply-To whole: an answer joins its ticket by
/// either, and one that names it only further back opens a ticket of its own. So does one over the
/// size limit, whose headers alone are read.
#[sqlx::test]
async fn an_answer_with_many_references_joins_its_ticket_by_the_last_or_in_reply_to(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    crate::customers::add_domain(&db, brightfield, "brightfield.test", &CustomerAccess::All)
        .await
        .unwrap();
    let ada = "ada@brightfield.test";
    let first_read = references_with_ours_before(99);
    let too_far = references_with_ours_before(100);
    let in_reply_to = format!("{too_far}{IN_REPLY_TO}");
    let large = 40 * 1024;
    let server = ScriptedServer::start(
        vec![
            message(ada, "1@brightfield.test", "Scans", "They are blank."),
            answer(ada, "By In-Reply-To", &in_reply_to, 10),
            answer(ada, "By the first read", &first_read, 10),
            answer(ada, "Too far back", &too_far, 10),
            answer(ada, "Large, by In-Reply-To", &in_reply_to, large),
            answer(ada, "Large, by the first read", &first_read, large),
            answer(ada, "Large, too far back", &too_far, large),
        ],
        None,
    )
    .await;
    let mut config = server.mailbox();
    config.max_message_bytes = 20 * 1024;
    assert_eq!(read_once(&db, config).await.last_error, None);

    let mut threads = Vec::new();
    for listed in api.get("/api/tickets").await.as_array().unwrap() {
        let ticket = api.get(&format!("/api/tickets/{}", listed["number"])).await;
        let messages = ticket["timeline"].as_array().unwrap();
        for message in messages {
            let large = message["subject"].as_str().unwrap().starts_with("Large");
            let text = message["body_text"].as_str().unwrap();
            assert_eq!(text.contains("was too large to read"), large, "{message}");
        }
        let subjects: Vec<String> = messages
            .iter()
            .map(|m| m["subject"].as_str().unwrap().to_owned())
            .collect();
        threads.push(subjects);
    }
    threads.sort();
    assert_eq!(
        threads,
        [
            vec!["Large, too far back"],
            vec![
                "Scans",
                "By In-Reply-To",
                "By the first read",
                "Large, by In-Reply-To",
                "Large, by the first read",
            ],
            vec!["Too far back"],
        ]
    );
}

/// An answer to a closed ticket that waits in the inbox is known as one by the same references: by
/// any of its In-Reply-To or the last 100 of its References, and the ticket an agent opens from it
/// follows the closed one. One that names it only further back answers none.
#[sqlx::test]
async fn an_answer_waiting_in_the_inbox_follows_its_closed_ticket_by_the_same_references(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let closed = testing::ticket(&db, brightfield, None, "1@brightfield.test").await;
    testing::set_state(&db, closed, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    let guest = "guest@elsewhere.test";
    let first_read = references_with_ours_before(99);
    let too_far = references_with_ours_before(100);
    let server = ScriptedServer::start(
        vec![
            answer(guest, "In-Reply-To", &format!("{too_far}{IN_REPLY_TO}"), 10),
            answer(guest, "In-Reply-To alone", IN_REPLY_TO, 10),
            answer(guest, "First read", &first_read, 10),
            answer(guest, "Too far back", &too_far, 10),
        ],
        None,
    )
    .await;
    assert_eq!(read_once(&db, server.mailbox()).await.last_error, None);

    let mut follows = Vec::new();
    for message in api.get("/api/inbox").await.as_array().unwrap() {
        let (status, opened) = api
            .call(
                "POST",
                &format!("/api/inbox/{}/ticket", message["id"].as_str().unwrap()),
                Some(json!({"customer_id": brightfield})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{opened}");
        let ticket = api.get(&format!("/api/tickets/{}", opened["number"])).await;
        follows.push((
            message["subject"].as_str().unwrap().to_owned(),
            message["answers_closed"]["number"].as_i64(),
            ticket["follows"]["number"].as_i64(),
        ));
    }
    let closed = Some(closed);
    assert_eq!(
        follows,
        [
            ("In-Reply-To".to_owned(), closed, closed),
            ("In-Reply-To alone".to_owned(), closed, closed),
            ("First read".to_owned(), closed, closed),
            ("Too far back".to_owned(), None, None),
        ]
    );
}

const NOT_GIVEN: &str = "[This message could not be read: the mail server did not give it. Only \
                         its headers were kept.]";

/// Reads a mailbox of two messages from a server with `fault` at the first: the error, if any,
/// and the inbox.
async fn read_two(
    db: &PgPool,
    api: &Client,
    fault: Fault,
) -> (Option<String>, Vec<(String, String, String)>) {
    let sender = "someone@elsewhere.test";
    let messages = vec![
        message(sender, "1@elsewhere.test", "First", "It jams."),
        message(sender, "2@elsewhere.test", "Second", "Again."),
    ];
    let server = ScriptedServer::start(messages, Some(fault)).await;
    let error = read_once(db, server.mailbox()).await.last_error;
    if matches!(fault, Fault::Unsized { .. }) {
        assert!(!server.fetches().contains(&"1 (UID BODY.PEEK[])".into()));
    }
    (error, inbox_texts(api).await)
}

fn second() -> (String, String, String) {
    entry("someone@elsewhere.test", "Second", "Again.")
}

/// A message gone between the listing and its turn is skipped, and the one after it is read.
#[sqlx::test]
async fn a_message_gone_before_its_turn_is_skipped(db: PgPool) {
    let api = Client::new(&db).await;
    let read = read_two(&db, &api, Fault::Gone { uid: 1 }).await;
    assert_eq!(read, (None, vec![second()]));
}

fn refuses(items: &'static str, why: &'static str) -> Fault {
    Fault::Refuses { uid: 1, items, why }
}

/// A message the server refuses to give whole is kept with its headers, and the one after it is
/// read.
#[sqlx::test]
async fn a_message_refused_whole_is_kept_with_its_headers(db: PgPool) {
    let api = Client::new(&db).await;
    let read = read_two(&db, &api, refuses("BODY.PEEK[]", "that message is damaged")).await;
    let first = entry("someone@elsewhere.test", "First", NOT_GIVEN);
    assert_eq!(read, (None, vec![first, second()]));
}

/// So is one whose text the server answers to be nothing.
#[sqlx::test]
async fn a_message_answered_with_nothing_is_kept_with_its_headers(db: PgPool) {
    let api = Client::new(&db).await;
    let read = read_two(&db, &api, Fault::Nil { uid: 1 }).await;
    let first = entry("someone@elsewhere.test", "First", NOT_GIVEN);
    assert_eq!(read, (None, vec![first, second()]));
}

/// So is one listed without its size, which is never asked for whole.
#[sqlx::test]
async fn a_message_of_unknown_size_is_kept_with_its_headers(db: PgPool) {
    let api = Client::new(&db).await;
    let read = read_two(&db, &api, Fault::Unsized { uid: 1 }).await;
    let first = entry("someone@elsewhere.test", "First", NOT_GIVEN);
    assert_eq!(read, (None, vec![first, second()]));
}

/// A message whose headers are refused too waits in the inbox as an unreadable one that says so,
/// and the one after it is read.
#[sqlx::test]
async fn a_message_refused_with_its_headers_waits_as_unreadable(db: PgPool) {
    let api = Client::new(&db).await;
    let read = read_two(&db, &api, refuses("BODY.PEEK", "that message is damaged")).await;
    let first = entry(
        "(unreadable)",
        "(unreadable message)",
        "[This message could not be read: the mail server did not give it.]",
    );
    assert_eq!(read, (None, vec![first, second()]));
}

/// A refusal that the server calls temporary, of the message or of its headers, keeps nothing: the
/// state of the mail says so, and the next read asks for the message again.
#[sqlx::test]
async fn a_temporary_refusal_is_asked_for_again(db: PgPool) {
    let api = Client::new(&db).await;
    let unavailable = "[UNAVAILABLE] try later";
    let (error, inbox) = read_two(&db, &api, refuses("BODY.PEEK[]", unavailable)).await;
    let error = error.unwrap();
    assert!(
        error.starts_with("fetching a message") && error.contains("try later"),
        "{error}"
    );
    assert_eq!(inbox, []);

    let large = || {
        vec![large(
            "someone@elsewhere.test",
            "3@elsewhere.test",
            "Third",
            None,
        )]
    };
    let server = ScriptedServer::start(large(), Some(refuses("BODY.PEEK", unavailable))).await;
    let mut config = server.mailbox();
    config.max_message_bytes = 2048;
    let error = read_once(&db, config.clone()).await.last_error.unwrap();
    assert!(
        error.starts_with("fetching the headers of a message"),
        "{error}"
    );
    assert_eq!(inbox_texts(&api).await, []);

    // The mailbox on a server that gives them now.
    config.port = ScriptedServer::start(large(), None).await.port;
    assert_eq!(read_once(&db, config).await.last_error, None);
    assert_eq!(
        inbox_texts(&api).await,
        [entry("someone@elsewhere.test", "Third", TOO_LARGE)]
    );
}

/// A message over the limit whose headers reach the cap after `kept`, `beyond_by` bytes into
/// `last`.
fn headers_over_the_cap(kept: &str, last: &str, beyond_by: usize) -> String {
    let padding = HEADER_CAP - kept.len() - beyond_by;
    let line = format!("X-Padding: {}\r\n", "x".repeat(51));
    let mut lines = line.repeat(padding / line.len() - 1);
    let rest = padding - lines.len() - "X-Padding: \r\n".len();
    lines.push_str(&format!("X-Padding: {}\r\n", "x".repeat(rest)));
    format!("{kept}{lines}{last}\r\nX-Last: 1\r\n\r\nHello.")
}

/// Of headers longer than what is read of them only whole ones count: a subject that goes on
/// beyond, on its line or on the next, is none, and without a whole sender the message waits as an
/// unreadable one.
#[sqlx::test]
async fn only_whole_headers_are_read(db: PgPool) {
    let api = Client::new(&db).await;
    let from = "From: someone@elsewhere.test\r\n";
    let subject = "Subject: Scans\r\n of the rack";
    let server = ScriptedServer::start(
        vec![
            headers_over_the_cap(from, subject, "Subject: Sc".len()),
            headers_over_the_cap(from, subject, "Subject: Scans\r\n".len()),
            headers_over_the_cap(from, subject, "Subject: Scans\r\n of".len()),
            headers_over_the_cap("Subject: Scans\r\n", from.trim_end(), from.len() - 4),
        ],
        None,
    )
    .await;
    let mut config = server.mailbox();
    config.max_message_bytes = 2048;
    assert_eq!(read_once(&db, config).await.last_error, None);
    let text = "[This message was too large to read (256.0 KiB). Only its headers were kept.]";
    let no_subject = entry("someone@elsewhere.test", "", text);
    assert_eq!(
        inbox_texts(&api).await,
        [
            no_subject.clone(),
            no_subject.clone(),
            no_subject,
            entry("(unreadable)", "(unreadable message)", text),
        ]
    );
}

/// A mail server that stops answering, or only says that it is there, is given up at whatever
/// step it stops, and the state of the mail says at which; what was read before is kept.
#[sqlx::test]
async fn a_mail_server_that_stops_answering_is_given_up_at_any_step(db: PgPool) {
    let silent = Timeouts {
        connect: PATIENT,
        silence: SHORT,
        step: PATIENT,
    };
    let busy = Timeouts {
        silence: PATIENT,
        step: SHORT,
        ..silent
    };
    let api = Client::new(&db).await;
    let steps = [
        ("LOGIN", "logging in to the IMAP server"),
        ("SELECT", "selecting the mailbox"),
        ("UID FETCH 1:*", "listing the new messages"),
        ("UID FETCH 2 (UID BODY.PEEK[])", "fetching a message"),
        ("UID FETCH 3", "fetching the headers of a message"),
    ];
    // All at once, each in a mailbox of its own, so that the waits are one.
    let reads = steps.into_iter().flat_map(|(at, step)| {
        [
            (Fault::SilentAt(at), silent, "no answer for 2s"),
            (Fault::BusyAt(at), busy, "not done after 2s"),
        ]
        .map(|(fault, timeouts, why)| {
            let db = &db;
            async move {
                let case = Uuid::new_v4();
                let sender = "someone@elsewhere.test";
                let messages = vec![
                    message(sender, &format!("1-{case}"), "First", "It jams."),
                    message(sender, &format!("2-{case}"), "Second", "Again."),
                    large(sender, &format!("3-{case}"), "Third", None),
                ];
                let server = ScriptedServer::start(messages, Some(fault)).await;
                let mut config = server.mailbox();
                config.mailbox = case.to_string();
                config.max_message_bytes = 2048;
                config.timeouts = timeouts;
                let error = read_once(db, config).await.last_error.expect(at);
                assert!(
                    error.starts_with(step) && error.contains(why),
                    "{at}: {error}"
                );
            }
        })
    });
    futures_util::future::join_all(reads).await;
    let mut subjects: Vec<_> = inbox_texts(&api).await.into_iter().map(|m| m.1).collect();
    subjects.sort();
    // The first of the four reads that got to a message, the second of the two that got to it.
    assert_eq!(
        subjects,
        ["First", "First", "First", "First", "Second", "Second"]
    );
}

/// A mail server that does not answer the farewell has been read all the same, and one that never
/// agrees on TLS is given up too, as the state of the mail tells an agent who may view it.
#[sqlx::test]
async fn a_silent_farewell_is_no_failure_and_a_silent_handshake_is_one(db: PgPool) {
    let sender = "someone@elsewhere.test";
    let one = vec![message(sender, "1@elsewhere.test", "First", "It jams.")];
    let server = ScriptedServer::start(one, Some(Fault::SilentAt("LOGOUT"))).await;
    let mut config = server.mailbox();
    config.timeouts.silence = SHORT;
    let activity = read_once(&db, config).await;
    assert_eq!(activity.last_error, None);
    assert!(activity.last_success_at.is_some());

    // The kernel accepts the connection, and nobody ever speaks on it.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let url = format!("imaps://helpdesk:helpdesk@localhost:{port}/INBOX");
    let mut config = MailboxConfig::from_url(&url, None).unwrap();
    config.host = "127.0.0.1".into();
    config.timeouts.connect = SHORT;
    let tracker = Tracker::new("mail".into(), vec![]);
    let reader = tokio::spawn(imap::poll(
        db.clone(),
        config,
        Duration::from_secs(3600),
        tracker.clone(),
        crate::clock::Clock::system(),
    ));
    let mut api = Client::new(&db).await;
    api.state.mail = MailStatus {
        reading: Some(tracker),
        sending: None,
    };
    let waited = async {
        loop {
            let state = api.get("/api/admin/mail").await;
            if let Some(error) = state["reading"]["last_error"].as_str() {
                return error.to_owned();
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let error = tokio::time::timeout(PATIENT, waited).await.unwrap();
    reader.abort();
    assert_eq!(
        error,
        "TLS handshake with the IMAP server: timed out: not done after 2s"
    );
}

/// A message that takes longer to arrive than the silence allowed is read, as long as it keeps
/// arriving.
#[sqlx::test]
async fn a_message_that_keeps_arriving_slowly_is_read(db: PgPool) {
    let api = Client::new(&db).await;
    let sender = "someone@elsewhere.test";
    let body = "x".repeat(4000);
    let server = ScriptedServer::start(
        vec![message(sender, "1@elsewhere.test", "Slow", &body)],
        Some(Fault::Slow {
            pause: Duration::from_millis(250),
        }),
    )
    .await;
    let mut config = server.mailbox();
    config.timeouts.silence = SHORT;
    let started = std::time::Instant::now();
    assert_eq!(read_once(&db, config).await.last_error, None);
    assert!(started.elapsed() > SHORT);
    assert_eq!(inbox_texts(&api).await, [entry(sender, "Slow", &body)]);
}

/// The test mail server gives the sizes and the start of the headers that the reader asks for: a
/// message over the limit waits with what it was, those before and after it are read whole.
#[sqlx::test]
#[ignore = "needs the local test mail server (podman compose up -d)"]
async fn the_test_mail_server_s_message_over_the_limit_is_kept_without_its_body(db: PgPool) {
    use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
    let api = Client::new(&db).await;
    // The test mail server makes a mailbox for an address it does not know, whose user and
    // password are the address: this test's own.
    let address = format!("limits-{}@helpdesk.test", Uuid::new_v4());
    let smtp = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous("127.0.0.1")
        .port(25025)
        .build();
    let sender = "someone@elsewhere.test";
    let large = large(sender, "2@elsewhere.test", "Holiday photos", None);
    let envelope = lettre::address::Envelope::new(
        Some(sender.parse().unwrap()),
        vec![address.parse().unwrap()],
    )
    .unwrap();
    for raw in [
        &message(sender, "1@elsewhere.test", "Before", "It jams."),
        &large,
        &message(sender, "3@elsewhere.test", "After", "It still jams."),
    ] {
        smtp.send_raw(&envelope, raw.as_bytes()).await.unwrap();
    }

    let login = address.replace('@', "%40");
    let url = format!("imap://{login}:{login}@127.0.0.1:25143/INBOX");
    let mut config = MailboxConfig::from_url(&url, None).unwrap();
    config.import_existing = true;
    config.max_message_bytes = 2048;
    assert_eq!(read_once(&db, config).await.last_error, None);
    let texts = inbox_texts(&api).await;
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert_eq!(texts[0], entry(sender, "Before", "It jams."));
    // The size is the server's, which changes the headers.
    let (from, subject, text) = &texts[1];
    assert_eq!(
        (from.as_str(), subject.as_str()),
        (sender, "Holiday photos")
    );
    assert!(
        text.starts_with("[This message was too large to read ("),
        "{text}"
    );
    assert_eq!(texts[2], entry(sender, "After", "It still jams."));
    let raw: Vec<u8> = sqlx::query_scalar("SELECT raw FROM messages WHERE subject = $1")
        .bind("Holiday photos")
        .fetch_one(&db)
        .await
        .unwrap();
    let raw = String::from_utf8(raw).unwrap();
    assert!(raw.contains("Subject: Holiday photos"), "{raw}");
    assert!(!raw.contains("xxxx"), "the body was fetched: {raw}");
}
