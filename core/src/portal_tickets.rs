//! The tickets a requester sees in the portal, and the conversation of each (docs/domain-rules.md,
//! "Portal"; ADR 0017): their own and, for a key requester, every ticket of their customer. Which
//! tickets is decided in one place, [`seen`] with [`Whose`]: every read of the portal goes through
//! it, and a ticket it leaves out is not found, as one that does not exist. A requester also opens
//! tickets of their own here ([`open`]).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{Error, Result, rule};
use crate::portal::SignedInRequester;
use crate::sentences::PerLanguage;
use crate::tickets::{Direction, TicketState};
use crate::topics::TicketTopic;

/// The most tickets the list gives, the last changed first, as the agents' list.
const LIST_LIMIT: i64 = 200;

/// A ticket as the requester's list shows it.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortalTicket {
    pub number: i64,
    pub title: String,
    pub state: TicketState,
    /// What the ticket is about: its topic's path from the top of the list, in each language of
    /// the product, `{"en": "Account › Unlock", "it": "Account › Sblocco"}`; none until an agent
    /// gives it one. Given also when the topic is hidden from requesters or retired.
    pub topic: Option<PerLanguage>,
    /// When the ticket last changed.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A ticket the requester sees, with its conversation.
#[derive(Debug, Serialize, ToSchema)]
pub struct PortalTicketDetail {
    pub number: i64,
    pub title: String,
    pub state: TicketState,
    /// As in the list.
    pub topic: Option<PerLanguage>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When the ticket last changed.
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// The messages the help desk received on the ticket and the replies it sent to the requester,
    /// at one of their addresses, oldest first; to a key requester, the replies sent to anyone of
    /// their customer, each once. Never an internal note, a draft, a proposal, a reply still
    /// waiting to leave or sent to someone else, nor an announcement.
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
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(sqlx::FromRow)]
struct Seen {
    id: Uuid,
    number: i64,
    title: String,
    state: TicketState,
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
    async fn of(db: &PgPool, requester: &SignedInRequester) -> Result<Whose> {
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
            "SELECT t.id, t.number, t.title, t.state, t.topic_id, t.created_at, t.updated_at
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
async fn seen(db: &PgPool, whose: Whose, which: Which<'_>) -> Result<Vec<Seen>> {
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
/// [`LIST_LIMIT`]).
pub async fn list(
    db: &PgPool,
    requester: &SignedInRequester,
    states: Option<&[TicketState]>,
) -> Result<Vec<PortalTicket>> {
    let whose = Whose::of(db, requester).await?;
    let tickets = seen(db, whose, Which::InStates(states)).await?;
    let topics = crate::topics::by_id(db).await?;
    Ok(tickets
        .into_iter()
        .map(|t| PortalTicket {
            number: t.number,
            title: t.title,
            state: t.state,
            topic: topic_path(&topics, t.topic_id),
            updated_at: t.updated_at,
        })
        .collect())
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
    // Every message received on the ticket is shown, whoever it came from, those received before
    // the ticket was moved from another customer included. A reply is stored once for each person
    // it went to, as an agent replying to the key requesters, or resolving a parent's children,
    // sends it. A requester reads the copies sent to one of their addresses, as their mailbox
    // received them; a key requester, who speaks for their customer, the copies sent to an address
    // that still belongs to one of their customer's people, so not a reply sent to another
    // customer's people when the ticket was moved to the key requester's customer without those
    // people. Each reply is read once, the requester's own copy when there is one: its copies are
    // queued by one agent in one transaction, so they share their author, body and time,
    // created_at taking the transaction's now() by default, which two replies written apart never
    // do.
    let conversation: Vec<PortalMessage> = sqlx::query_as(
        "SELECT id, direction, author, yours, body, created_at FROM (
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
                    m.body_text AS body, m.created_at
             FROM messages m
             LEFT JOIN requester_addresses a
                    ON m.direction = 'outbound' AND a.address = m.to_address
             LEFT JOIN requesters r ON r.id = a.requester_id
             WHERE m.ticket_id = $1 AND m.announcement_id IS NULL
               AND (m.direction = 'inbound'
                    OR (m.sent_at IS NOT NULL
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
/// None, as signed out, for a requester who departed, moved to another customer or lost the
/// address they signed in with, or whose customer was offboarded, since the request found them
/// signed in. Returns the ticket's number.
pub async fn open(
    db: &PgPool,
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
    let offered = crate::topics::offered_to_requesters(db).await?;
    if !crate::topics::is_offered(&offered, new.topic_id) {
        return Err(Error::NotFound("topic"));
    }
    let customer = requester.customer_id;
    let mut tx = db.begin().await?;
    // The customer, then the requester, in the order of every change to them, so that a change
    // made at the same time, which ends the requester's sessions, is either seen here or waits for
    // the ticket: the customer offboarded, the requester departing, moving or merged away.
    let active: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM customers WHERE id = $1 AND offboarded_at IS NULL FOR SHARE",
    )
    .bind(customer)
    .fetch_optional(&mut *tx)
    .await?;
    if active.is_none() {
        return Ok(None);
    }
    let name: Option<Option<String>> = sqlx::query_scalar(
        "SELECT r.name FROM requesters r
         WHERE r.id = $1 AND r.customer_id = $2 AND r.departed_at IS NULL
           AND EXISTS (SELECT 1 FROM requester_addresses a
                       WHERE a.address = $3 AND a.requester_id = r.id)
         FOR SHARE OF r",
    )
    .bind(requester.id)
    .bind(customer)
    .bind(&requester.address)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(name) = name else {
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
    let id = Uuid::new_v4();
    let inserted = crate::tickets::insert_opened(
        &mut tx,
        id,
        customer,
        Some(requester.id),
        title,
        Some(new.topic_id),
    )
    .await;
    let number = match inserted {
        Ok(number) => number,
        // Retired since the topics were read: no longer offered.
        Err(sqlx::Error::Database(e)) if e.constraint() == Some("tickets_topic_not_retired") => {
            return Err(Error::NotFound("topic"));
        }
        Err(e) => return Err(e.into()),
    };
    let assets: Vec<Uuid> = new.asset_id.into_iter().collect();
    crate::catalog::link_on_opening(&mut tx, id, customer, &assets).await?;
    // A message received without a Message-ID, from the address they signed in with, which
    // replies then go to as to the address a requester last wrote from on a ticket.
    let message_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, from_name, subject,
                               body_text, written_in_portal)
         VALUES ($1, $2, 'inbound', $3, $4, $5, $6, true)",
    )
    .bind(message_id)
    .bind(id)
    .bind(&requester.address)
    .bind(&name)
    .bind(title)
    .bind(message)
    .execute(&mut *tx)
    .await?;
    crate::mail::emit_received(
        &mut tx,
        message_id,
        Some(number),
        &requester.address,
        name.as_deref(),
        title,
        message,
    )
    .await?;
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
