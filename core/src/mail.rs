//! Incoming mail: routing each received message to a ticket or to the inbox.
//!
//! Routing follows docs/domain-rules.md ("Incoming messages"):
//! a reply joins its ticket, a new message from a known requester opens a ticket, and anything
//! else waits in the inbox, as does everything from a departed requester or an offboarded
//! customer ("People", "Customers, assets and services"). A message a mail system wrote by itself
//! joins the ticket it answers without changing it, and waits in the inbox rather than open one.

use mail_parser::{Message, MessageParser};
use sqlx::{Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::requesters::Recognised;
use crate::tickets::{Opener, Opening, Priority, TicketState};

/// The most text kept of a message, in bytes, the line saying that it was cut included.
const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// The last line of a text that was cut.
const CUT_NOTICE: &str = "\n[The text was cut here: at most 1 MiB of a message's text is kept.]";

/// `text` as it is kept: whole up to [`MAX_TEXT_BYTES`], a longer one cut at a character boundary
/// with [`CUT_NOTICE`] as its last line.
fn kept_text(mut text: String) -> String {
    if text.len() > MAX_TEXT_BYTES {
        text.truncate(text.floor_char_boundary(MAX_TEXT_BYTES - CUT_NOTICE.len()));
        text.push_str(CUT_NOTICE);
    }
    text
}

/// The most characters kept of a message's subject, the ellipsis of a cut one included.
const MAX_SUBJECT_CHARS: usize = 500;

/// The most characters kept of a sender's name, the ellipsis of a cut one included.
const MAX_NAME_CHARS: usize = 200;

/// How many of the messages listed in References are read: the last, the nearest to the answer.
const MAX_REFERENCES: usize = 100;

/// A decoded header `text` as it is kept: trimmed, and one longer than `max` characters cut, with
/// an ellipsis as the last of them.
fn kept_header(text: &str, max: usize) -> String {
    let text = text.trim();
    if text.chars().nth(max).is_none() {
        return text.to_owned();
    }
    text.chars().take(max - 1).chain(['…']).collect()
}

/// The first word of a header's value as written, in lower case, without the comments and what
/// follows a `;`, which are for people and parameters; none when nothing is left.
fn first_word(value: &[u8]) -> Option<String> {
    let mut words = String::new();
    let mut comments = 0_u32;
    let mut bytes = value.iter();
    while let Some(&byte) = bytes.next() {
        match byte {
            // Within a comment a backslash takes the next character as it is.
            b'\\' if comments > 0 => drop(bytes.next()),
            b'(' => {
                comments += 1;
                words.push(' ');
            }
            b')' if comments > 0 => comments -= 1,
            b';' if comments == 0 => break,
            _ if comments == 0 => words.push(char::from(byte)),
            _ => {}
        }
    }
    let word = words.split_ascii_whitespace().next()?;
    Some(word.to_ascii_lowercase())
}

/// Whether a mail system wrote the message by itself, as an out-of-office reply, by its headers:
/// `Auto-Submitted` (RFC 3834) with any value but `no` or, when the message has none,
/// `Precedence` with a value that mail systems give their automatic replies. `list` is not one of
/// them: people write through mailing lists. A delivery report (RFC 3464) is none either, whatever
/// it says of itself: it is treated as any other message.
fn is_automatic(message: &Message) -> bool {
    let delivery_report = message.is_content_type("multipart", "report")
        && message
            .content_type()
            .and_then(|c| c.attribute("report-type"))
            .is_some_and(|report| report.eq_ignore_ascii_case("delivery-status"));
    if delivery_report {
        return false;
    }
    let words = |name: &'static str| -> Vec<String> {
        let headers = message.headers().all(name);
        headers.filter_map(|h| first_word(h.raw_value())).collect()
    };
    let submitted = words("Auto-Submitted");
    if submitted.is_empty() {
        let automatic = ["auto_reply", "bulk", "junk"];
        return words("Precedence")
            .iter()
            .any(|word| automatic.contains(&word.as_str()));
    }
    submitted.iter().any(|word| word != "no")
}

/// Why at most the headers of a message are kept.
#[derive(Debug, Clone, Copy)]
pub enum HeadersOnly {
    /// It has `size` bytes, more than the limit.
    TooLarge { size: u64 },
    /// The mail server did not give the whole message, or not its size.
    NotGiven,
}

impl HeadersOnly {
    /// The text kept in place of the message's body, whose `headers` are empty when the server did
    /// not give them either.
    fn notice(self, headers: &[u8]) -> String {
        let why = match self {
            HeadersOnly::TooLarge { size } => {
                format!("was too large to read ({})", readable_size(size))
            }
            HeadersOnly::NotGiven => {
                "could not be read: the mail server did not give it".to_owned()
            }
        };
        let kept = if headers.is_empty() {
            ""
        } else {
            " Only its headers were kept."
        };
        format!("[This message {why}.{kept}]")
    }
}

/// `bytes` as a person reads a size, such as "31.4 MiB".
fn readable_size(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    match bytes {
        ..KIB => format!("{bytes} bytes"),
        KIB..MIB => format!("{:.1} KiB", bytes as f64 / KIB as f64),
        MIB.. => format!("{:.1} MiB", bytes as f64 / MIB as f64),
    }
}

/// A received e-mail, reduced to what routing and display need.
#[derive(Debug, Clone)]
pub struct Incoming {
    pub rfc_message_id: Option<String>,
    pub in_reply_to: Vec<String>,
    /// At most the last 100.
    pub references: Vec<String>,
    pub from_address: String,
    /// At most 200 characters: a longer name is cut, and ends with an ellipsis.
    pub from_name: Option<String>,
    /// At most 500 characters, cut as the name is.
    pub subject: String,
    /// At most 1 MiB: a longer text is cut, and says so in its last line.
    pub body_text: String,
    /// A mail system wrote it by itself ([`is_automatic`]).
    pub automatic: bool,
    pub raw: Vec<u8>,
}

impl Incoming {
    /// Parses a raw RFC 5322 message. Returns `None` when it has no usable sender.
    pub fn parse(raw: &[u8]) -> Option<Incoming> {
        let message = MessageParser::default().parse(raw)?;
        let from = message.from()?.first()?;
        let from_address = from.address()?.trim().to_lowercase();
        match from_address.rsplit_once('@') {
            Some((local, domain)) if !local.is_empty() && !domain.is_empty() => {}
            _ => return None,
        }
        // PostgreSQL text cannot hold NUL characters.
        let clean = |s: &str| s.replace('\0', "");
        let list = |l: Option<mail_parser::TextList<'_>>| -> Vec<String> {
            l.map(|l| l.iter().map(|s| s.replace('\0', "")).collect())
                .unwrap_or_default()
        };
        let mut references = list(message.references());
        references.drain(..references.len().saturating_sub(MAX_REFERENCES));
        Some(Incoming {
            rfc_message_id: message.message_id().map(clean),
            in_reply_to: list(message.in_reply_to()),
            references,
            from_name: from.name().map(|n| kept_header(&clean(n), MAX_NAME_CHARS)),
            from_address: clean(&from_address),
            subject: kept_header(
                &clean(message.subject().unwrap_or_default()),
                MAX_SUBJECT_CHARS,
            ),
            body_text: kept_text(message.body_text(0).map(|b| clean(&b)).unwrap_or_default()),
            automatic: is_automatic(&message),
            raw: raw.to_vec(),
        })
    }
}

/// Where a message ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routed {
    /// Already stored earlier (same Message-ID).
    Duplicate,
    /// Attached to an existing ticket as a reply.
    Reply { ticket_id: Uuid },
    /// Opened a new ticket.
    NewTicket { ticket_id: Uuid },
    /// Waiting in the inbox for an agent.
    Inbox,
}

/// Stores `incoming`, received now by `clock`, and routes it, inside `tx`.
pub async fn route(
    tx: &mut Transaction<'_, Postgres>,
    clock: &Clock,
    incoming: &Incoming,
) -> anyhow::Result<Routed> {
    if let Some(id) = &incoming.rfc_message_id {
        let seen: bool =
            sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM messages WHERE rfc_message_id = $1)")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
        if seen {
            return Ok(Routed::Duplicate);
        }
    }

    let at = clock.now();
    // 1. Everything from a departed requester or an offboarded customer waits in the inbox,
    //    replies included.
    if waits_in_the_inbox(tx, &incoming.from_address).await? {
        insert_message(tx, incoming, None, at).await?;
        return Ok(Routed::Inbox);
    }

    // 2. A reply to a message already on a ticket joins that ticket, unless the ticket is closed:
    //    then the ticket it opens follows the closed one.
    let thread: Vec<&str> = incoming
        .in_reply_to
        .iter()
        .chain(&incoming.references)
        .map(String::as_str)
        .collect();
    let mut follows = None;
    match answered(tx, &thread).await? {
        Some(Answered::Open(ticket_id)) => {
            let at = crate::ticket_history::instant_on(tx, ticket_id, clock).await?;
            let message = insert_message(tx, incoming, Some(ticket_id), at).await?;
            // An automatic one changes nothing on the ticket, not even when it last changed.
            if incoming.automatic {
                return Ok(Routed::Reply { ticket_id });
            }
            // A reply reopens a waiting or resolved ticket, and always counts as an update.
            crate::tickets::reopen(tx, ticket_id, message, None, at)
                .await
                .map_err(crate::error::Error::into_anyhow)?;
            return Ok(Routed::Reply { ticket_id });
        }
        Some(Answered::Closed(closed)) => follows = Some(closed),
        None => {}
    }

    // 3. An automatic message opens no ticket and registers no requester.
    if incoming.automatic {
        insert_message(tx, incoming, None, at).await?;
        return Ok(Routed::Inbox);
    }

    // 4. Identify the sender: a registered requester, or a domain registered on a customer.
    let Some((requester_id, customer_id)) =
        identify_sender(tx, &incoming.from_address, incoming.from_name.as_deref()).await?
    else {
        insert_message(tx, incoming, None, at).await?;
        return Ok(Routed::Inbox);
    };

    // 5. A new message from a known requester opens a ticket, one answering a closed ticket too:
    //    the sender's, which may be another customer's than the closed ticket's.
    let ticket_id = Uuid::new_v4();
    let title = if incoming.subject.is_empty() {
        "(no subject)"
    } else {
        incoming.subject.as_str()
    };
    crate::tickets::insert_opened(
        tx,
        Opening {
            id: ticket_id,
            opener: Opener::Mail,
            customer: customer_id,
            requester: Some(requester_id),
            title,
            priority: Priority::Normal,
            topic: None,
            follows,
            at,
        },
    )
    .await?;
    insert_message(tx, incoming, Some(ticket_id), at).await?;
    Ok(Routed::NewTicket { ticket_id })
}

/// The SQL expression for the id of the ticket a message answers, recognised by its mail headers,
/// not by its sender: that of the latest message on a ticket among those whose Message-ID is in
/// `$thread`, an SQL array of the message's In-Reply-To and References; null when no message there
/// is on a ticket. Closed or not is for the query it is put into to judge, of this ticket only:
/// an older closed one in the thread does not count. Expands to a literal, to put into `concat!`.
macro_rules! answered_ticket {
    ($thread:literal) => {
        concat!(
            "(SELECT answered.ticket_id FROM messages answered
              WHERE answered.rfc_message_id = ANY(",
            $thread,
            ") AND answered.ticket_id IS NOT NULL
              ORDER BY answered.created_at DESC LIMIT 1)"
        )
    };
}
pub(crate) use answered_ticket;

/// The ticket a message answers, by its mail headers.
enum Answered {
    /// A ticket that is not closed, which the message joins.
    Open(Uuid),
    /// A closed ticket, which the ticket the message opens follows.
    Closed(Uuid),
}

/// The ticket answered by a message whose In-Reply-To and References are `thread`, as
/// `answered_ticket!` finds it.
async fn answered(
    tx: &mut Transaction<'_, Postgres>,
    thread: &[&str],
) -> sqlx::Result<Option<Answered>> {
    if thread.is_empty() {
        return Ok(None);
    }
    let found: Option<(Uuid, TicketState)> = sqlx::query_as(concat!(
        "SELECT t.id, t.state FROM tickets t WHERE t.id = ",
        answered_ticket!("$1")
    ))
    .bind(thread)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.map(|(ticket, state)| {
        if state == TicketState::Closed {
            Answered::Closed(ticket)
        } else {
            Answered::Open(ticket)
        }
    }))
}

/// Whether the sender is a departed requester or a requester of an offboarded customer or, when
/// not a requester, writes from a domain registered on an offboarded customer. The requester is
/// locked, so that one departing or coming back meanwhile is seen.
async fn waits_in_the_inbox(
    tx: &mut Transaction<'_, Postgres>,
    address: &str,
) -> anyhow::Result<bool> {
    let requester: Option<bool> = sqlx::query_scalar(
        "SELECT r.departed_at IS NOT NULL OR c.offboarded_at IS NOT NULL
         FROM requester_addresses a
         JOIN requesters r ON r.id = a.requester_id
         JOIN customers c ON c.id = r.customer_id
         WHERE a.address = $1
         FOR SHARE OF r",
    )
    .bind(address)
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(waits) = requester {
        return Ok(waits);
    }
    let domain = address.rsplit_once('@').map(|(_, d)| d).unwrap_or_default();
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM customer_domains d JOIN customers c ON c.id = d.customer_id
                        WHERE d.domain = $1 AND c.offboarded_at IS NOT NULL)",
    )
    .bind(domain)
    .fetch_one(&mut **tx)
    .await?)
}

/// Returns the requester and their customer, creating the requester when only the domain is
/// known. Departed requesters and senders of offboarded customers count as unidentified.
async fn identify_sender(
    tx: &mut Transaction<'_, Postgres>,
    address: &str,
    name: Option<&str>,
) -> anyhow::Result<Option<(Uuid, Uuid)>> {
    let customer_id = match crate::requesters::recognise(tx, address).await? {
        Recognised::Requester { id, customer } => return Ok(Some((id, customer))),
        Recognised::Domain { customer } => customer,
        // A departed requester, one of an offboarded customer, or an address of no registered
        // domain: not identified.
        Recognised::Excluded | Recognised::Unknown => return Ok(None),
    };
    let requester_id =
        crate::requesters::create(tx, customer_id, address, name, &CustomerAccess::All)
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Some((requester_id, customer_id)))
}

async fn insert_message(
    tx: &mut Transaction<'_, Postgres>,
    incoming: &Incoming,
    ticket_id: Option<Uuid>,
    at: OffsetDateTime,
) -> anyhow::Result<Uuid> {
    let id = Uuid::new_v4();
    // `in_reply_to` holds one id: the others go with the references, so that a message sorted from
    // the inbox is known to answer the same messages as a routed one.
    let others_answered = incoming.in_reply_to.iter().skip(1);
    let references: Vec<&String> = others_answered
        .filter(|id| !incoming.references.contains(id))
        .chain(&incoming.references)
        .collect();
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, rfc_message_id, in_reply_to, \"references\",
                               from_address, from_name, subject, body_text, automatic, raw,
                               created_at)
         VALUES ($1, $2, 'inbound', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(id)
    .bind(ticket_id)
    .bind(&incoming.rfc_message_id)
    .bind(incoming.in_reply_to.first())
    .bind(references)
    .bind(&incoming.from_address)
    .bind(&incoming.from_name)
    .bind(&incoming.subject)
    .bind(&incoming.body_text)
    .bind(incoming.automatic)
    .bind(&incoming.raw)
    .bind(at)
    .execute(&mut **tx)
    .await?;
    let ticket_number: Option<i64> = match ticket_id {
        Some(ticket) => Some(
            sqlx::query_scalar("SELECT number FROM tickets WHERE id = $1")
                .bind(ticket)
                .fetch_one(&mut **tx)
                .await?,
        ),
        None => None,
    };
    emit_received(
        tx,
        Received {
            id,
            ticket_number,
            from_address: &incoming.from_address,
            from_name: incoming.from_name.as_deref(),
            subject: &incoming.subject,
            body_text: &incoming.body_text,
            automatic: incoming.automatic,
        },
    )
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(id)
}

/// A message received by e-mail or written in the portal, as add-ons hear of it.
pub(crate) struct Received<'a> {
    pub id: Uuid,
    /// The ticket it is on; none in the inbox.
    pub ticket_number: Option<i64>,
    pub from_address: &'a str,
    pub from_name: Option<&'a str>,
    pub subject: &'a str,
    pub body_text: &'a str,
    pub automatic: bool,
}

/// Records that `message` was received, for the add-ons registered for `message.received`.
pub(crate) async fn emit_received(
    tx: &mut Transaction<'_, Postgres>,
    message: Received<'_>,
) -> crate::error::Result<()> {
    crate::addons::emit(
        tx,
        crate::addons::MESSAGE_RECEIVED,
        serde_json::json!({
            "message_id": message.id,
            "ticket_number": message.ticket_number,
            "from_address": message.from_address,
            "from_name": message.from_name,
            "subject": message.subject,
            "body_text": message.body_text,
            "automatic": message.automatic,
        }),
    )
    .await
}

/// Routes one fetched message. A message that cannot be parsed or routed is parked in the inbox
/// as it is, so that one bad message never stops the ones after it.
pub async fn store(
    tx: &mut Transaction<'_, Postgres>,
    clock: &Clock,
    uid: i64,
    raw: &[u8],
) -> anyhow::Result<()> {
    route_or_park(tx, clock, uid, Incoming::parse(raw), raw, "").await
}

/// Routes, or parks, a message of which at most the `headers` were fetched, as [`store`] does the
/// others: its text says why in place of the body.
pub async fn store_headers(
    tx: &mut Transaction<'_, Postgres>,
    clock: &Clock,
    uid: i64,
    headers: &[u8],
    why: HeadersOnly,
) -> anyhow::Result<()> {
    let notice = why.notice(headers);
    let incoming = Incoming::parse(headers).map(|incoming| Incoming {
        body_text: notice.clone(),
        ..incoming
    });
    route_or_park(tx, clock, uid, incoming, headers, &notice).await
}

/// Routes `incoming`, or parks what was fetched of it, `raw`, with the text `parked_text`: when
/// it has no usable sender, `None`, or cannot be routed.
async fn route_or_park(
    tx: &mut Transaction<'_, Postgres>,
    clock: &Clock,
    uid: i64,
    incoming: Option<Incoming>,
    raw: &[u8],
    parked_text: &str,
) -> anyhow::Result<()> {
    if let Some(incoming) = incoming {
        let mut attempt = sqlx::Connection::begin(&mut **tx).await?;
        match route(&mut attempt, clock, &incoming).await {
            Ok(routed) => {
                attempt.commit().await?;
                tracing::debug!(uid, ?routed, "routed message");
                return Ok(());
            }
            Err(error) => {
                attempt.rollback().await?;
                tracing::warn!(
                    uid,
                    error = format!("{error:#}"),
                    "could not route a message; parked in the inbox"
                );
            }
        }
    } else {
        tracing::warn!(
            uid,
            "a message without a usable sender; parked in the inbox"
        );
    }
    park(tx, raw, parked_text, clock.now()).await
}

/// Puts an unreadable message in the inbox with its raw bytes and `body_text`, empty unless there
/// is something to say of it. It is marked as automatic when its headers say so, as any other.
async fn park(
    tx: &mut Transaction<'_, Postgres>,
    raw: &[u8],
    body_text: &str,
    at: OffsetDateTime,
) -> anyhow::Result<()> {
    let automatic = MessageParser::default()
        .parse(raw)
        .is_some_and(|message| is_automatic(&message));
    sqlx::query(
        "INSERT INTO messages (id, direction, from_address, subject, body_text, automatic, raw,
                               created_at)
         VALUES ($1, 'inbound', '(unreadable)', '(unreadable message)', $2, $3, $4, $5)",
    )
    .bind(Uuid::new_v4())
    .bind(body_text)
    .bind(automatic)
    .bind(raw)
    .bind(at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    fn mail(from: &str, id: &str, in_reply_to: Option<&str>) -> Incoming {
        let mut raw = format!(
            "From: Ada Ferrini <{from}>\r\nTo: helpdesk@helpdesk.test\r\nMessage-ID: <{id}>\r\nSubject: PC will not start\r\n"
        );
        if let Some(parent) = in_reply_to {
            raw.push_str(&format!("In-Reply-To: <{parent}>\r\n"));
        }
        raw.push_str("\r\nIt shows a black screen.\r\n");
        Incoming::parse(raw.as_bytes()).expect("test mail parses")
    }

    async fn customer(db: &PgPool, name: &str, domain: Option<&str>) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO customers (id, name) VALUES ($1, $2)")
            .bind(id)
            .bind(name)
            .execute(db)
            .await
            .unwrap();
        if let Some(domain) = domain {
            sqlx::query("INSERT INTO customer_domains (domain, customer_id) VALUES ($1, $2)")
                .bind(domain)
                .bind(id)
                .execute(db)
                .await
                .unwrap();
        }
        id
    }

    async fn route_one(db: &PgPool, incoming: &Incoming) -> Routed {
        let mut tx = db.begin().await.unwrap();
        let routed = route(&mut tx, &Clock::system(), incoming).await.unwrap();
        tx.commit().await.unwrap();
        routed
    }

    #[test]
    fn parses_sender_and_headers() {
        let m = mail(
            "Ada@Brightfield.test",
            "a1@brightfield.test",
            Some("p@helpdesk.test"),
        );
        assert_eq!(m.from_address, "ada@brightfield.test");
        assert_eq!(m.from_name.as_deref(), Some("Ada Ferrini"));
        assert_eq!(m.rfc_message_id.as_deref(), Some("a1@brightfield.test"));
        assert_eq!(m.in_reply_to, vec!["p@helpdesk.test"]);
        assert_eq!(m.subject, "PC will not start");
        assert!(m.body_text.contains("black screen"));
    }

    #[sqlx::test]
    async fn unknown_sender_goes_to_the_inbox(db: PgPool) {
        assert_eq!(
            route_one(
                &db,
                &mail("someone@elsewhere.test", "x1@elsewhere.test", None)
            )
            .await,
            Routed::Inbox
        );
        let tickets: i64 = sqlx::query_scalar("SELECT count(*) FROM tickets")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(tickets, 0);
    }

    #[sqlx::test]
    async fn known_domain_creates_the_requester_and_opens_a_ticket(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        let (customer_id, title): (Uuid, String) =
            sqlx::query_as("SELECT customer_id, title FROM tickets WHERE id = $1")
                .bind(ticket_id)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(customer_id, brightfield);
        assert_eq!(title, "PC will not start");
        let requesters: i64 =
            sqlx::query_scalar("SELECT count(*) FROM requesters WHERE customer_id = $1")
                .bind(brightfield)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(requesters, 1);
    }

    #[sqlx::test]
    async fn a_reply_joins_its_ticket_and_reopens_it(db: PgPool) {
        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        crate::testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query("UPDATE tickets SET state = 'resolved' WHERE id = $1")
            .bind(ticket_id)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            route_one(
                &db,
                &mail(
                    "ada@brightfield.test",
                    "a2@brightfield.test",
                    Some("a1@brightfield.test")
                )
            )
            .await,
            Routed::Reply { ticket_id }
        );
        let state: String = sqlx::query_scalar("SELECT state FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(state, "open");
    }

    /// A reply reopening a waiting ticket is a change of state by that message, which add-ons
    /// also get as `message.received`; one joining an open ticket changes no state.
    #[sqlx::test]
    async fn a_reply_reopening_its_ticket_is_recorded_as_changed_by_it(db: PgPool) {
        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        let reply =
            |id: &'static str| mail("ada@brightfield.test", id, Some("a1@brightfield.test"));
        route_one(&db, &reply("a2@brightfield.test")).await;
        assert_eq!(
            crate::testing::state_changes(&db).await,
            Vec::<serde_json::Value>::new()
        );

        crate::testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query(
            "UPDATE tickets SET state = 'waiting', waiting_reason = 'customer' WHERE id = $1",
        )
        .bind(ticket_id)
        .execute(&db)
        .await
        .unwrap();
        route_one(&db, &reply("a3@brightfield.test")).await;
        let (number, message): (i64, Uuid) = sqlx::query_as(
            "SELECT t.number, m.id FROM tickets t JOIN messages m ON m.ticket_id = t.id
             WHERE m.rfc_message_id = 'a3@brightfield.test'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(
            crate::testing::state_changes(&db).await,
            [
                serde_json::json!({"ticket_number": number, "old_state": "waiting",
                "new_state": "open", "changed_by": {"kind": "message", "message_id": message}})
            ]
        );
    }

    #[sqlx::test]
    async fn a_reply_to_a_closed_ticket_opens_a_new_one(db: PgPool) {
        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        crate::testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query("UPDATE tickets SET state = 'closed' WHERE id = $1")
            .bind(ticket_id)
            .execute(&db)
            .await
            .unwrap();
        let routed = route_one(
            &db,
            &mail(
                "ada@brightfield.test",
                "a2@brightfield.test",
                Some("a1@brightfield.test"),
            ),
        )
        .await;
        assert!(matches!(routed, Routed::NewTicket { ticket_id: other } if other != ticket_id));
    }

    #[sqlx::test]
    async fn the_requester_answering_our_reply_lands_on_the_same_ticket(db: PgPool) {
        use crate::testing;
        use crate::tickets::{self, TicketState};

        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        let number: i64 = sqlx::query_scalar("SELECT number FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&db)
            .await
            .unwrap();
        let agent = testing::agent(&db, "marco@northgate.test").await;
        tickets::reply(
            &db,
            &Clock::system(),
            &testing::sender(),
            number,
            &tickets::Reply {
                author: agent,
                body: "Restart it.",
                then: TicketState::Waiting,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        let ours: String =
            sqlx::query_scalar("SELECT rfc_message_id FROM messages WHERE direction = 'outbound'")
                .fetch_one(&db)
                .await
                .unwrap();

        let answer = mail("ada@brightfield.test", "a2@brightfield.test", Some(&ours));
        assert_eq!(route_one(&db, &answer).await, Routed::Reply { ticket_id });
        assert_eq!(testing::state(&db, number).await, "open");
    }

    /// A key requester answering a reply on a ticket without a requester writes on that ticket,
    /// which reopens and stays without a requester.
    #[sqlx::test]
    async fn a_key_requester_s_answer_joins_the_ticket_without_becoming_its_requester(db: PgPool) {
        use crate::testing;
        use crate::tickets::{self, TicketState};

        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
        crate::key_requesters::mark(&db, lena, None).await.unwrap();
        let number = testing::ticket(&db, brightfield, None, "alert@monitor.test").await;
        let agent = testing::agent(&db, "marco@northgate.test").await;
        tickets::reply(
            &db,
            &Clock::system(),
            &testing::sender(),
            number,
            &tickets::Reply {
                author: agent,
                body: "The backup failed overnight; we are on it.",
                then: TicketState::Waiting,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        let ours: String =
            sqlx::query_scalar("SELECT rfc_message_id FROM messages WHERE direction = 'outbound'")
                .fetch_one(&db)
                .await
                .unwrap();

        let answer = mail("lena@brightfield.test", "l1@brightfield.test", Some(&ours));
        let Routed::Reply { .. } = route_one(&db, &answer).await else {
            panic!("the answer did not join the ticket");
        };
        let ticket = tickets::detail_without_remote_sessions(&db, number)
            .await
            .unwrap();
        assert!(ticket.requester.is_none(), "she became its requester");
        assert_eq!(ticket.state, TicketState::Open);
        assert_eq!(ticket.timeline.len(), 3);
    }

    #[sqlx::test]
    async fn the_same_message_is_stored_once(db: PgPool) {
        let m = mail("someone@elsewhere.test", "x1@elsewhere.test", None);
        assert_eq!(route_one(&db, &m).await, Routed::Inbox);
        assert_eq!(route_one(&db, &m).await, Routed::Duplicate);
    }

    #[sqlx::test]
    async fn replies_from_offboarded_customers_go_to_the_inbox(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await;
        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(brightfield)
            .execute(&db)
            .await
            .unwrap();
        let reply = mail(
            "ada@brightfield.test",
            "a2@brightfield.test",
            Some("a1@brightfield.test"),
        );
        assert_eq!(route_one(&db, &reply).await, Routed::Inbox);
    }

    #[sqlx::test]
    async fn a_message_that_cannot_be_routed_is_parked_and_does_not_block(db: PgPool) {
        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let bad = b"From: <@brightfield.test>\r\nMessage-ID: <bad@brightfield.test>\r\nSubject: x\r\n\r\nbody\r\n";
        let good = b"From: Ada Ferrini <ada@brightfield.test>\r\nMessage-ID: <good@brightfield.test>\r\nSubject: Printer\r\n\r\nIt jams.\r\n";
        let mut tx = db.begin().await.unwrap();
        store(&mut tx, &Clock::system(), 1, bad).await.unwrap();
        store(&mut tx, &Clock::system(), 2, good).await.unwrap();
        tx.commit().await.unwrap();
        let parked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM messages WHERE ticket_id IS NULL AND from_address = '(unreadable)'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let tickets: i64 = sqlx::query_scalar("SELECT count(*) FROM tickets")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!((parked, tickets), (1, 1));
    }

    #[sqlx::test]
    async fn a_nul_byte_in_the_body_is_dropped(db: PgPool) {
        customer(&db, "Brightfield", Some("brightfield.test")).await;
        let raw = b"From: Ada Ferrini <ada@brightfield.test>\r\nMessage-ID: <nul@brightfield.test>\r\nSubject: x\r\n\r\nbefore\0after\r\n";
        let mut tx = db.begin().await.unwrap();
        store(&mut tx, &Clock::system(), 1, raw).await.unwrap();
        tx.commit().await.unwrap();
        let body: String = sqlx::query_scalar("SELECT body_text FROM messages")
            .fetch_one(&db)
            .await
            .unwrap();
        assert!(body.starts_with("beforeafter"));
    }

    #[sqlx::test]
    async fn senders_of_offboarded_customers_go_to_the_inbox(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await;
        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(brightfield)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            route_one(
                &db,
                &mail("ada@brightfield.test", "a2@brightfield.test", None)
            )
            .await,
            Routed::Inbox
        );
        assert_eq!(
            route_one(
                &db,
                &mail("bruno@brightfield.test", "b1@brightfield.test", None)
            )
            .await,
            Routed::Inbox
        );
    }

    #[sqlx::test]
    async fn a_customer_that_comes_back_gets_its_mail_again(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };
        crate::customers::offboard(&db, brightfield).await.unwrap();
        assert_eq!(
            route_one(
                &db,
                &mail("ada@brightfield.test", "a2@brightfield.test", None)
            )
            .await,
            Routed::Inbox
        );

        crate::customers::bring_back(&db, brightfield)
            .await
            .unwrap();
        let reply = mail(
            "ada@brightfield.test",
            "a3@brightfield.test",
            Some("a1@brightfield.test"),
        );
        assert_eq!(route_one(&db, &reply).await, Routed::Reply { ticket_id });
        assert!(matches!(
            route_one(
                &db,
                &mail("ada@brightfield.test", "a4@brightfield.test", None)
            )
            .await,
            Routed::NewTicket { ticket_id: other } if other != ticket_id
        ));
        assert!(
            matches!(
                route_one(
                    &db,
                    &mail("bruno@brightfield.test", "b1@brightfield.test", None)
                )
                .await,
                Routed::NewTicket { .. }
            ),
            "its domains identify new requesters again"
        );
    }

    #[sqlx::test]
    async fn every_message_from_a_departed_requester_waits_in_the_inbox(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", Some("brightfield.test")).await;
        let ada = crate::testing::requester(&db, brightfield, "ada@brightfield.test").await;
        crate::requesters::add_address(&db, ada, "ada@home.test", &CustomerAccess::All)
            .await
            .unwrap();
        let Routed::NewTicket { ticket_id } = route_one(
            &db,
            &mail("ada@brightfield.test", "a1@brightfield.test", None),
        )
        .await
        else {
            panic!("expected a new ticket");
        };

        crate::requesters::depart(&db, ada).await.unwrap();
        for (from, id, reply_to) in [
            ("ada@brightfield.test", "a2@brightfield.test", None),
            ("ada@home.test", "h1@home.test", None),
            (
                "ada@brightfield.test",
                "a3@brightfield.test",
                Some("a1@brightfield.test"),
            ),
            ("ada@home.test", "h2@home.test", Some("a1@brightfield.test")),
        ] {
            assert_eq!(
                route_one(&db, &mail(from, id, reply_to)).await,
                Routed::Inbox,
                "{id} from {from}"
            );
        }

        crate::requesters::bring_back(&db, ada).await.unwrap();
        assert_eq!(
            route_one(
                &db,
                &mail("ada@home.test", "h3@home.test", Some("a1@brightfield.test"))
            )
            .await,
            Routed::Reply { ticket_id }
        );
        assert!(matches!(
            route_one(&db, &mail("ada@home.test", "h4@home.test", None)).await,
            Routed::NewTicket { .. }
        ));
    }

    #[sqlx::test]
    async fn any_address_of_a_requester_identifies_them(db: PgPool) {
        let brightfield = customer(&db, "Brightfield", None).await;
        let ada = crate::testing::requester(&db, brightfield, "ada@brightfield.test").await;
        crate::requesters::add_address(&db, ada, "ada.ferrini@home.test", &CustomerAccess::All)
            .await
            .unwrap();
        let Routed::NewTicket { ticket_id } =
            route_one(&db, &mail("ada.ferrini@home.test", "h1@home.test", None)).await
        else {
            panic!("expected a new ticket");
        };
        let requester: Uuid = sqlx::query_scalar("SELECT requester_id FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(requester, ada);

        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(brightfield)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(
            route_one(
                &db,
                &mail(
                    "ada.ferrini@home.test",
                    "h2@home.test",
                    Some("h1@home.test")
                )
            )
            .await,
            Routed::Inbox,
            "every address of an offboarded customer's requester waits in the inbox"
        );
    }
}
