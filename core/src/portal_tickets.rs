//! The tickets a requester sees in the portal, and the conversation of each (docs/domain-rules.md,
//! "Portal"; ADR 0017): their own and, for a key requester, every ticket of their customer. Which
//! tickets is decided in one place, [`seen`] with [`Whose`]: every read of the portal goes through
//! it, and a ticket it leaves out is not found, as one that does not exist. A requester also opens
//! tickets of their own here ([`open`]).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::clock::Clock;
use crate::error::{Error, Result, rule};
use crate::portal::SignedInRequester;
use crate::sentences::PerLanguage;
use crate::tickets::{Direction, Opener, Opening, Priority, TicketState};
use crate::topics::TicketTopic;
use crate::waiting::{WaitingReason, agreed_date_as_written};

/// The most tickets the list gives, the last changed first, as the agents' list.
const LIST_LIMIT: i64 = 200;

/// The tickets a requester sees, as their list shows them.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortalTicketList {
    /// For a key requester, their customer's name: the list holds every ticket of it, their
    /// colleagues' and those without a requester included. None for any other requester, whose
    /// list holds only their own tickets. Read on every request, as whether they are a key
    /// requester is.
    pub customer: Option<String>,
    pub tickets: Vec<PortalTicket>,
}

/// A ticket as the requester's list shows it.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortalTicket {
    pub number: i64,
    pub title: String,
    pub state: TicketState,
    /// What a waiting ticket waits for; none in any other state.
    pub waiting_reason: Option<WaitingReason>,
    /// The day the intervention the ticket waits for is agreed for, as year, month and day; none
    /// with any other reason.
    #[serde(serialize_with = "agreed_date_as_written")]
    #[schema(value_type = Option<String>, format = Date)]
    pub agreed_date: Option<Date>,
    /// Whose ticket it is: always the requester's own in a list that is not a key requester's.
    pub requester: PortalTicketRequester,
    /// What the ticket is about: its topic's path from the top of the list, in each language of
    /// the product, `{"en": "Account › Unlock", "it": "Account › Sblocco"}`; none until an agent
    /// gives it one. Given also when the topic is hidden from requesters or retired.
    pub topic: Option<PerLanguage>,
    /// When the ticket last changed.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Whose a ticket in the requester's list is.
#[derive(Debug, Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PortalTicketRequester {
    /// The requester's own.
    You,
    /// A colleague's, in a key requester's list: another requester of their customer, departed or
    /// not, by name or, without one, by the address they registered first; none when they have
    /// neither, as a departed requester whose last address passed to someone else.
    Colleague { name: Option<String> },
    /// A ticket without a requester, in a key requester's list.
    #[serde(rename = "none")]
    NoRequester,
}

/// A ticket the requester sees, with its conversation.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortalTicketDetail {
    pub number: i64,
    pub title: String,
    pub state: TicketState,
    /// As in the list.
    pub waiting_reason: Option<WaitingReason>,
    /// As in the list.
    #[serde(serialize_with = "agreed_date_as_written")]
    #[schema(value_type = Option<String>, format = Date)]
    pub agreed_date: Option<Date>,
    /// As in the list.
    pub topic: Option<PerLanguage>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When the ticket last changed.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// The messages the help desk received on the ticket and the replies it sent to the requester,
    /// at one of their addresses, oldest first; to a key requester, the replies sent to anyone of
    /// their customer, each once. Never a message received from an address that belongs to a
    /// person of another customer than the ticket's, as on a ticket moved without its people, an
    /// internal note, a draft, a proposal, a reply still waiting to leave or sent to someone else,
    /// nor an announcement.
    pub conversation: Vec<PortalMessage>,
}

/// A message of a ticket's conversation, as the requester reads it.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct PortalMessage {
    pub id: Uuid,
    /// `inbound` for a message the help desk received, `outbound` for a reply it sent.
    pub direction: Direction,
    /// Who wrote it, as its e-mail named them: for a message received, its sender's name, else
    /// their address; for a reply, the help desk's name, if it has one.
    pub author: Option<String>,
    /// The requester wrote it, from one of their addresses.
    pub yours: bool,
    /// A mail system wrote it by itself, such as an out-of-office reply, from the address of its
    /// author.
    pub automatic: bool,
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Seen {
    id: Uuid,
    number: i64,
    customer_id: Uuid,
    requester_id: Option<Uuid>,
    title: String,
    state: TicketState,
    waiting_reason: Option<WaitingReason>,
    agreed_date: Option<Date>,
    topic_id: Option<Uuid>,
    created_at: OffsetDateTime,
    updated_at: OffsetDateTime,
}

/// Which of the tickets the requester sees to read.
enum Which<'a> {
    /// Those in these states, or in any state; the last changed first, at most [`LIST_LIMIT`].
    InStates(Option<&'a [TicketState]>),
    /// The one with this number.
    Numbered(i64),
}

/// Whose tickets a requester sees: the tickets they are the requester of or, for a key requester,
/// every ticket of their customer, those without a requester included. A requester's tickets are
/// always of their customer, so a key requester's own are among them.
#[derive(Clone, Copy)]
enum Whose {
    Own(Uuid),
    OfCustomer(Uuid),
}

impl Whose {
    /// Whose tickets `requester` sees. Whether they are a key requester is read on every request,
    /// never kept in the session, so that becoming one or stopping applies from the next request.
    async fn of(db: impl PgExecutor<'_>, requester: &SignedInRequester) -> Result<Whose> {
        let customer: Option<Uuid> =
            sqlx::query_scalar("SELECT customer_id FROM key_requesters WHERE requester_id = $1")
                .bind(requester.id)
                .fetch_optional(db)
                .await?;
        Ok(customer.map_or(Whose::Own(requester.id), Whose::OfCustomer))
    }

    /// The customer of a key requester.
    fn key_customer(self) -> Option<Uuid> {
        match self {
            Whose::Own(_) => None,
            Whose::OfCustomer(customer) => Some(customer),
        }
    }
}

/// A query of the tickets `t` whose `$by` is `$1` that are not parents, followed by `$rest`. The
/// one place that decides what the portal shows, with [`Whose`]: never a parent, even one the
/// requester is the requester of. A parent gathers what every customer the failure affects wrote
/// and was told; the requester sees their customer's child instead.
macro_rules! seen_query {
    ($by:literal, $rest:literal) => {
        concat!(
            "SELECT t.id, t.number, t.customer_id, t.requester_id, t.title, t.state,
                    t.waiting_reason, t.agreed_date, t.topic_id, t.created_at, t.updated_at
             FROM tickets t
             WHERE ",
            $by,
            " = $1 AND NOT ",
            crate::parents::ticket_is_parent!(),
            $rest
        )
    };
}

/// The tickets `whose` sees, `which` of them.
async fn seen(db: impl PgExecutor<'_>, whose: Whose, which: Which<'_>) -> Result<Vec<Seen>> {
    // A query for each, rather than one condition for all, which a prepared query plans for every
    // requester alike: with a key requester's customer as an alternative beside the requester, the
    // planner read every ticket of the help desk to find the parents, for each list. A requester's
    // list is looked up by the index on requesters, a key requester's by the one on customers, and
    // the ticket the portal reads again on a timer by its number.
    let (sql, by) = match (&which, whose) {
        (Which::InStates(_), Whose::Own(requester)) => (
            seen_query!(
                "t.requester_id",
                " AND ($2::text[] IS NULL OR t.state = ANY($2))
                 ORDER BY t.updated_at DESC, t.number DESC
                 LIMIT $3"
            ),
            requester,
        ),
        (Which::InStates(_), Whose::OfCustomer(customer)) => (
            seen_query!(
                "t.customer_id",
                " AND ($2::text[] IS NULL OR t.state = ANY($2))
                 ORDER BY t.updated_at DESC, t.number DESC
                 LIMIT $3"
            ),
            customer,
        ),
        (Which::Numbered(_), Whose::Own(requester)) => (
            seen_query!("t.requester_id", " AND t.number = $2"),
            requester,
        ),
        (Which::Numbered(_), Whose::OfCustomer(customer)) => {
            (seen_query!("t.customer_id", " AND t.number = $2"), customer)
        }
    };
    let query = sqlx::query_as(sql).bind(by);
    let query = match which {
        Which::InStates(states) => query.bind(states).bind(LIST_LIMIT),
        Which::Numbered(number) => query.bind(number),
    };
    Ok(query.fetch_all(db).await?)
}

/// The path of a ticket's topic, `topic_id`, among all `topics`, as the portal gives it.
fn topic_path(topics: &HashMap<Uuid, TicketTopic>, topic_id: Option<Uuid>) -> Option<PerLanguage> {
    topic_id
        .and_then(|id| topics.get(&id))
        .map(|topic| topic.path.clone())
}

/// The tickets the requester sees, in `states` when given, the last changed first (at most
/// [`LIST_LIMIT`]), and whose each is.
pub async fn list(
    db: &PgPool,
    requester: &SignedInRequester,
    states: Option<&[TicketState]>,
) -> Result<PortalTicketList> {
    let whose = Whose::of(db, requester).await?;
    let tickets = seen(db, whose, Which::InStates(states)).await?;
    let topics = crate::topics::by_id(db).await?;
    // Only a key requester's list holds tickets of anyone else: the colleagues whose tickets it
    // holds are named, and nobody is looked up for any other requester. A colleague stands there
    // by the address they registered first, as in the agents' lists, never by the one a reply on
    // the ticket went to, which the portal does not say.
    let colleagues: HashMap<Uuid, Option<String>> = match whose {
        Whose::Own(_) => HashMap::new(),
        Whose::OfCustomer(_) => {
            let ids: Vec<Uuid> = tickets
                .iter()
                .filter_map(|t| t.requester_id)
                .filter(|id| *id != requester.id)
                .collect();
            sqlx::query_as::<_, (Uuid, Option<String>)>(
                "SELECT id, coalesce(nullif(btrim(name), ''), requester_first_address(id))
                 FROM requesters WHERE id = ANY($1)",
            )
            .bind(ids)
            .fetch_all(db)
            .await?
            .into_iter()
            .collect()
        }
    };
    let tickets = tickets
        .into_iter()
        .map(|t| PortalTicket {
            number: t.number,
            title: t.title,
            state: t.state,
            waiting_reason: t.waiting_reason,
            agreed_date: t.agreed_date,
            requester: match t.requester_id {
                None => PortalTicketRequester::NoRequester,
                Some(id) if id == requester.id => PortalTicketRequester::You,
                Some(id) => PortalTicketRequester::Colleague {
                    name: colleagues.get(&id).cloned().flatten(),
                },
            },
            topic: topic_path(&topics, t.topic_id),
            updated_at: t.updated_at,
        })
        .collect();
    Ok(PortalTicketList {
        customer: whose.key_customer().map(|_| requester.customer.clone()),
        tickets,
    })
}

/// The ticket numbered `number` with its conversation, when the requester sees it; not found
/// otherwise, as a ticket that does not exist.
pub async fn detail(
    db: &PgPool,
    requester: &SignedInRequester,
    number: i64,
) -> Result<PortalTicketDetail> {
    let whose = Whose::of(db, requester).await?;
    let ticket = seen(db, whose, Which::Numbered(number))
        .await?
        .pop()
        .ok_or(Error::NotFound("ticket"))?;
    // Every message received on the ticket is shown, but one from an address that now belongs to a
    // person of another customer than the ticket's, departed or not: so, once a ticket is moved to
    // another customer without its people, what they wrote is not, while a message from an address
    // that belongs to nobody, such as a supplier in copy, still is. The
    // ticket's history does not tell which were written before a move, as it does not know those
    // made before it was kept: the address's owner, read now, decides for every ticket. A requester's own
    // messages always show: their addresses are of their customer, which is the ticket's.
    //
    // A reply is stored once for each person it went to, as an agent replying to the key
    // requesters, or resolving a parent's children, sends it. A requester reads the copies sent to
    // one of their addresses, as their mailbox received them; a key requester, who speaks for their
    // customer, the copies sent to an address that still belongs to one of their customer's
    // people, so not a reply sent to another customer's people when the ticket was moved to the
    // key requester's customer without those people. Each reply is read once, the requester's own
    // copy when there is one: its copies are queued by one agent with one instant, so they share
    // their author, body and time (`tickets::Outgoing`), which two replies written apart never do.
    // The solution of a child sent on another child of the same requester's shows once that one left.
    let conversation: Vec<PortalMessage> = sqlx::query_as(
        "SELECT id, direction, author, yours, automatic, body, created_at FROM (
             SELECT DISTINCT ON (m.created_at,
                                 CASE WHEN m.direction = 'inbound' THEN m.id END,
                                 m.author_id, m.body_text)
                    m.id, m.direction,
                    CASE WHEN m.direction = 'inbound'
                         THEN coalesce(nullif(btrim(m.from_name), ''), m.from_address)
                         ELSE nullif(btrim(m.from_name), '') END AS author,
                    m.direction = 'inbound'
                        AND EXISTS (SELECT 1 FROM requester_addresses a
                                    WHERE a.address = m.from_address
                                      AND a.requester_id = $2) AS yours,
                    m.automatic, m.body_text AS body, m.created_at
             FROM messages m
             LEFT JOIN requester_addresses a
                    ON m.direction = 'outbound' AND a.address = m.to_address
             LEFT JOIN requesters r ON r.id = a.requester_id
             LEFT JOIN messages s ON s.id = m.sent_with
             WHERE m.ticket_id = $1 AND m.announcement_id IS NULL
               AND ((m.direction = 'inbound'
                     AND NOT EXISTS (SELECT 1 FROM requester_addresses o
                                     JOIN requesters p ON p.id = o.requester_id
                                     WHERE o.address = m.from_address
                                       AND p.customer_id <> $4))
                    OR (coalesce(m.sent_at, s.sent_at) IS NOT NULL
                        AND (a.requester_id = $2
                             OR r.customer_id = $3)))
             ORDER BY m.created_at, CASE WHEN m.direction = 'inbound' THEN m.id END,
                      m.author_id, m.body_text, a.requester_id = $2 DESC, m.id
         ) conversation
         ORDER BY created_at, id",
    )
    .bind(ticket.id)
    .bind(requester.id)
    .bind(whose.key_customer())
    .bind(ticket.customer_id)
    .fetch_all(db)
    .await?;
    // The portal reads the ticket again on a timer: the topics only for a ticket that has one.
    let topic = match ticket.topic_id {
        Some(_) => topic_path(&crate::topics::by_id(db).await?, ticket.topic_id),
        None => None,
    };
    Ok(PortalTicketDetail {
        number: ticket.number,
        title: ticket.title,
        state: ticket.state,
        waiting_reason: ticket.waiting_reason,
        agreed_date: ticket.agreed_date,
        topic,
        created_at: ticket.created_at,
        updated_at: ticket.updated_at,
        conversation,
    })
}

/// A ticket a requester opens in the portal: always their own, of their customer.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPortalTicket {
    pub title: String,
    /// What they need: the ticket's first message.
    pub message: String,
    /// What the ticket is about: a topic the portal offers, at any level.
    pub topic_id: Uuid,
    /// An asset the ticket is about, among those the portal offers: active, and held by the
    /// requester. Omit it, or give null, for none.
    #[serde(default)]
    pub asset_id: Option<Uuid>,
}

/// Opens a ticket for the requester, as they wrote it in the portal (docs/domain-rules.md,
/// "Portal"): of their customer, with them as requester and normal priority, the topic and the
/// asset they chose, and its first message, written in the portal from the address they signed in
/// with. Agents' replies go to that address, as to the address a requester last wrote from on a
/// ticket, until they write on the ticket by e-mail. It skips the inbox, and no e-mail confirms
/// it; add-ons hear of it as of a ticket an e-mail opened, by its message received. A topic the
/// portal does not offer, and an asset it does not, are not found, as ones that do not exist.
/// None, as signed out, when their session ended since the request found them signed in: they
/// departed, moved to another customer or lost the address it was opened with, or their customer
/// was offboarded. Returns the ticket's number.
pub async fn open(
    db: &PgPool,
    clock: &Clock,
    requester: &SignedInRequester,
    new: &NewPortalTicket,
) -> Result<Option<i64>> {
    let title = new.title.trim();
    if title.is_empty() {
        return rule("a ticket needs a title");
    }
    let message = new.message.trim();
    if message.is_empty() {
        return rule("a ticket needs a message saying what is needed");
    }
    let customer = requester.customer_id;
    let mut tx = db.begin().await?;
    let Some(writer) = lock_signed_in(&mut tx, requester).await? else {
        return Ok(None);
    };
    // Shared-locked after the requester, as every opening takes assets, so that retiring the asset
    // or giving it to someone else waits for the ticket.
    if let Some(asset) = new.asset_id {
        let held: Option<Uuid> = sqlx::query_scalar(
            "SELECT id FROM assets
             WHERE id = $1 AND customer_id = $2 AND holder_id = $3 AND retired_at IS NULL
             FOR SHARE",
        )
        .bind(asset)
        .bind(customer)
        .bind(requester.id)
        .fetch_optional(&mut *tx)
        .await?;
        if held.is_none() {
            return Err(Error::NotFound("asset"));
        }
    }
    // Last the topic and those above it, shared-locked, as every opening takes the topic after the
    // assets, so that hiding, retiring or moving any of them meanwhile waits for the ticket or is
    // seen here.
    if !crate::topics::lock_if_offered_to_requesters(&mut tx, new.topic_id).await? {
        return Err(Error::NotFound("topic"));
    }
    let id = Uuid::new_v4();
    let at = clock.now();
    let number = crate::tickets::insert_opened(
        &mut tx,
        Opening {
            id,
            opener: Opener::Portal,
            customer,
            requester: Some(requester.id),
            title,
            priority: Priority::Normal,
            topic: Some(new.topic_id),
            follows: None,
            at,
        },
    )
    .await?;
    let assets: Vec<Uuid> = new.asset_id.into_iter().collect();
    crate::catalog::link_on_opening(&mut tx, id, customer, &assets).await?;
    // At the ticket's own instant: that is how `ticket_reply_address` (migration 0061) knows the
    // message that opened the ticket in the portal, whose address replies go to. At another one,
    // replies would ignore it.
    insert_portal_message(
        &mut tx,
        Written {
            ticket: id,
            number,
            writer: &writer,
            subject: title,
            body: message,
            at,
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Some(number))
}

/// Locks the signed-in requester's customer, then the requester, in the order of every change to
/// them, so that a change made at the same time, which ends the requester's sessions, is either
/// seen here or waits for what the requester writes: the customer offboarded, the requester
/// departing, moving or merged away, or losing the address they signed in with. Their session is
/// read again, as it may go on with another address since the request read it
/// ([`crate::portal::end_sign_ins_with`]). None, as signed out, when it has ended or any of that
/// no longer holds.
async fn lock_signed_in(
    tx: &mut Transaction<'_, Postgres>,
    requester: &SignedInRequester,
) -> Result<Option<StillSignedIn>> {
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM customers WHERE id = $1 AND offboarded_at IS NULL FOR SHARE",
    )
    .bind(requester.customer_id)
    .fetch_optional(&mut **tx)
    .await?;
    if active.is_none() {
        return Ok(None);
    }
    Ok(sqlx::query_as(
        "SELECT r.name, s.address
         FROM requesters r JOIN requester_sessions s ON s.requester_id = r.id
         WHERE r.id = $1 AND r.customer_id = $2 AND r.departed_at IS NULL AND s.token_hash = $3
           AND EXISTS (SELECT 1 FROM requester_addresses a
                       WHERE a.address = s.address AND a.requester_id = r.id)
         FOR SHARE OF r",
    )
    .bind(requester.id)
    .bind(requester.customer_id)
    .bind(&requester.session)
    .fetch_optional(&mut **tx)
    .await?)
}

/// The signed-in requester, locked and still able to write in the portal.
#[derive(sqlx::FromRow)]
struct StillSignedIn {
    /// Their name, which what they write is written under.
    name: Option<String>,
    /// The address their session is signed in with now, which what they write is written from.
    address: String,
}

/// A message a requester wrote in the portal, on the ticket `ticket` numbered `number`.
struct Written<'a> {
    ticket: Uuid,
    number: i64,
    writer: &'a StillSignedIn,
    subject: &'a str,
    body: &'a str,
    /// When, by the core's clock.
    at: OffsetDateTime,
}

/// Stores `written` as a message received on its ticket, without a Message-ID, from the address
/// the requester is signed in with, marked as written in the portal, and records it for the add-ons
/// as a message received by e-mail; its id.
async fn insert_portal_message(
    tx: &mut Transaction<'_, Postgres>,
    written: Written<'_>,
) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let StillSignedIn { name, address } = written.writer;
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, from_name, subject,
                               body_text, written_in_portal, created_at)
         VALUES ($1, $2, 'inbound', $3, $4, $5, $6, true, $7)",
    )
    .bind(id)
    .bind(written.ticket)
    .bind(address)
    .bind(name)
    .bind(written.subject)
    .bind(written.body)
    .bind(written.at)
    .execute(&mut **tx)
    .await?;
    crate::mail::emit_received(
        tx,
        crate::mail::Received {
            id,
            ticket_number: Some(written.number),
            from_address: address,
            from_name: name.as_deref(),
            subject: written.subject,
            body_text: written.body,
            automatic: false,
        },
    )
    .await?;
    Ok(id)
}

/// A message a requester writes on a ticket in the portal.
#[derive(Debug, Deserialize, ToSchema)]
pub struct NewPortalMessage {
    pub body: String,
}

/// Writes the requester's message on the ticket numbered `number`, when they see it; not found
/// otherwise, as a ticket that does not exist. It counts as a message received by e-mail
/// (docs/domain-rules.md, "Portal"): it reopens a waiting or resolved ticket, and on a closed one
/// opens a new ticket for the requester, of their customer, with the closed ticket's title, which
/// follows the closed one for agents, as an e-mail answering it would; add-ons hear of it as of a
/// message received. It changes no address replies go to. None, as signed out, when their session
/// ended since the request found them signed in: they departed, moved to another customer or lost
/// the address it was opened with, or their customer was offboarded. Returns the number of the
/// ticket the message is on.
pub async fn write(
    db: &PgPool,
    clock: &Clock,
    requester: &SignedInRequester,
    number: i64,
    new: &NewPortalMessage,
) -> Result<Option<i64>> {
    let body = new.body.trim();
    if body.is_empty() {
        return rule("a message needs some text");
    }
    let mut tx = db.begin().await?;
    let Some(writer) = lock_signed_in(&mut tx, requester).await? else {
        return Ok(None);
    };
    // The ticket last, as every change locks it after the people on it, and only then whether the
    // requester sees it, so that one moved to another customer, given another requester or made a
    // parent meanwhile is seen as it is now. Whether they are a key requester is read under the
    // lock on them, which marking them takes.
    crate::tickets::lock(&mut tx, number).await?;
    let whose = Whose::of(&mut *tx, requester).await?;
    let seen = seen(&mut *tx, whose, Which::Numbered(number))
        .await?
        .pop()
        .ok_or(Error::NotFound("ticket"))?;
    let closed = seen.state == TicketState::Closed;
    let (ticket, number, at) = if closed {
        // A closed ticket changes no more: the message opens a ticket of the writer's own, which
        // follows it, as the e-mail of someone answering a closed ticket does, and without a
        // topic, which e-mail does not give either. Its message is written below at the ticket's own
        // instant, as when a ticket is opened in the portal, so that replies go to its address (see
        // `open`).
        let (id, at) = (Uuid::new_v4(), clock.now());
        let number = crate::tickets::insert_opened(
            &mut tx,
            Opening {
                id,
                opener: Opener::Portal,
                customer: requester.customer_id,
                requester: Some(requester.id),
                title: &seen.title,
                priority: Priority::Normal,
                topic: None,
                follows: Some(seen.id),
                at,
            },
        )
        .await?;
        (id, number, at)
    } else {
        let at = crate::ticket_history::instant_on(&mut tx, seen.id, clock).await?;
        (seen.id, number, at)
    };
    let message = insert_portal_message(
        &mut tx,
        Written {
            ticket,
            number,
            writer: &writer,
            subject: &seen.title,
            body,
            at,
        },
    )
    .await?;
    if !closed {
        crate::tickets::reopen(&mut tx, ticket, message, None, at).await?;
    }
    tx.commit().await?;
    Ok(Some(number))
}

/// An asset the requester holds, as the portal offers it for a new ticket.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct PortalAsset {
    pub id: Uuid,
    pub name: String,
    /// The name of its asset kind: laptop, printer, application, licence…
    pub kind: String,
}

/// The active assets the requester holds, by kind then name: those a ticket they open may be
/// about.
pub async fn held_assets(db: &PgPool, requester: &SignedInRequester) -> Result<Vec<PortalAsset>> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.name, k.name AS kind
         FROM assets a JOIN asset_kinds k ON k.id = a.kind_id
         WHERE a.holder_id = $1 AND a.customer_id = $2 AND a.retired_at IS NULL
         ORDER BY lower(k.name), lower(a.name), a.id",
    )
    .bind(requester.id)
    .bind(requester.customer_id)
    .fetch_all(db)
    .await?)
}
