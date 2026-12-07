//! The tickets a requester sees in the portal, and the conversation of each (docs/domain-rules.md,
//! "Portal"; ADR 0017): their own and, for a key requester, every ticket of their customer. Which
//! tickets is decided in one place, [`seen`]: every read of the portal goes through it, and a
//! ticket it leaves out is not found, as one that does not exist.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::{Error, Result};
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

/// The condition on ticket `t` that the requester `$1` sees it. The one place that decides what
/// the portal shows: the tickets the requester is the requester of and, for a key requester, every
/// ticket of their customer, those without a requester included; never a parent, even one the
/// requester is the requester of. A parent gathers what every customer the failure affects wrote
/// and was told; the requester sees their customer's child instead. Whether the requester is a key
/// requester is read with the tickets on every request, never kept in the session, so that becoming
/// one or stopping applies from the next request. Each side of the OR is looked up by its own index.
macro_rules! seen_by_requester {
    () => {
        concat!(
            "(t.requester_id = $1
              OR t.customer_id = (SELECT k.customer_id FROM key_requesters k
                                  WHERE k.requester_id = $1))
             AND NOT ",
            crate::parents::ticket_is_parent!()
        )
    };
}

/// The tickets `requester` sees, `which` of them (see `seen_by_requester!`).
async fn seen(db: &PgPool, requester: &SignedInRequester, which: Which<'_>) -> Result<Vec<Seen>> {
    // Apart, so that the ticket the portal reads again on a timer is looked up by its number,
    // which a filter left out by a null parameter would not be in a prepared query's plan.
    let query = match which {
        Which::InStates(states) => sqlx::query_as(concat!(
            "SELECT t.id, t.number, t.title, t.state, t.topic_id, t.created_at, t.updated_at
             FROM tickets t
             WHERE ",
            seen_by_requester!(),
            " AND ($2::text[] IS NULL OR t.state = ANY($2))
             ORDER BY t.updated_at DESC, t.number DESC
             LIMIT $3"
        ))
        .bind(requester.id)
        .bind(states)
        .bind(LIST_LIMIT),
        Which::Numbered(number) => sqlx::query_as(concat!(
            "SELECT t.id, t.number, t.title, t.state, t.topic_id, t.created_at, t.updated_at
             FROM tickets t
             WHERE t.number = $2 AND ",
            seen_by_requester!()
        ))
        .bind(requester.id)
        .bind(number),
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
    let tickets = seen(db, requester, Which::InStates(states)).await?;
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
    let ticket = seen(db, requester, Which::Numbered(number))
        .await?
        .pop()
        .ok_or(Error::NotFound("ticket"))?;
    // A reply is stored once for each person it went to, as an agent replying to the key
    // requesters, or resolving a parent's children, sends it. A requester reads the copies sent to
    // one of their addresses, as their mailbox received them; a key requester, who speaks for their
    // customer, the copies sent to anyone of their customer at an address that is still theirs, so
    // never a reply sent to another customer's people before the ticket was moved. Each reply is
    // read once: its copies, written together by one agent, share their time, author and body,
    // and the requester's own copy is the one shown.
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
                             OR r.customer_id = (SELECT k.customer_id FROM key_requesters k
                                                 WHERE k.requester_id = $2))))
             ORDER BY m.created_at, CASE WHEN m.direction = 'inbound' THEN m.id END,
                      m.author_id, m.body_text, a.requester_id = $2 DESC, m.id
         ) conversation
         ORDER BY created_at, id",
    )
    .bind(ticket.id)
    .bind(requester.id)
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
