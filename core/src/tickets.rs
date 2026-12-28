//! What agents do on a ticket: read it, write notes, reply to the requester, assign it and move
//! it between states. Rules are in docs/domain-rules.md ("Tickets").

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::postgres::PgQueryResult;
use sqlx::{PgExecutor, PgPool, Postgres, Transaction};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result, rule};
use crate::outbound::Sender;
use crate::requesters::SiteRef;
use crate::roles::Permission;
use crate::slas::TicketSla;
use crate::solution::{self, OutgoingMail, Written};
use crate::ticket_deadlines::{self, Kind, TicketDeadline};
use crate::ticket_history::{self, Changer, NewAssignee, NewValue};
use crate::waiting::{
    AgreedDateReached, NewState, Waiting, WaitingReason, WaitingRefused, agreed_date_as_written,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum TicketState {
    /// Someone has to act on it.
    Open,
    /// The help desk cannot go on with it for now, for a stated waiting reason.
    Waiting,
    /// An agent considers the work done; a reply from the requester reopens it.
    Resolved,
    /// Finished for good.
    Closed,
}

/// How a ticket came to be, set as it is opened and never changed: from `mail`, a message received
/// by e-mail opened it, by itself or with an agent who opened it from the inbox; from the
/// `portal`, a requester opened it there; from an `addon`; or opened by an `agent` by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum TicketOrigin {
    Mail,
    Portal,
    Addon,
    Agent,
}

/// How soon a ticket needs attention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

/// The agent `agent` gives the ticket the priority `priority`. When it is another one, the ticket takes
/// its SLA, if it has one, as it reads now, and its times start again
/// (`ticket_deadlines::start_again`).
pub async fn set_priority(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    priority: Priority,
    agent: Uuid,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let access = crate::agents::lock_signed_in(&mut tx, agent).await?;
    let (ticket_id, state) = lock_within(&mut tx, number, &access).await?;
    not_closed(state)?;
    let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
    let to = NewValue::Priority(priority);
    let by = Changer::Agent(agent);
    let changed = ticket_history::record(&mut tx, &[ticket_id], to, by, at).await?;
    // In the one statement that writes the ticket (`advisory_locks`, "The order of locks").
    sqlx::query(
        "UPDATE tickets t
         SET priority = $2, updated_at = now(), worked_on_by_agent = true,
             sla_version_id = CASE WHEN t.priority = $2 THEN t.sla_version_id ELSE (
                 SELECT v.id FROM sla_versions held
                 JOIN sla_versions v ON v.sla_id = held.sla_id
                 WHERE held.id = t.sla_version_id
                 ORDER BY v.number DESC LIMIT 1) END
         WHERE t.id = $1",
    )
    .bind(ticket_id)
    .bind(priority)
    .execute(&mut *tx)
    .await?;
    for (ticket, at) in changed {
        ticket_deadlines::start_again(&mut tx, ticket, at).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Gives the ticket the topic `topic`, at any level of the list, or none. A retired topic is
/// refused, while the one the ticket already has, retired or not, is written again; either way it
/// is the agent's work on the ticket, as changing its priority is. A topic given closes the open
/// topic proposal on the ticket.
pub async fn set_topic(db: &PgPool, number: i64, topic: Option<Uuid>) -> Result<()> {
    write_topic(db, number, topic, None).await
}

/// An agent's acceptance of a topic proposal.
pub struct Accepting {
    pub proposal: Uuid,
    pub agent: Uuid,
}

/// Gives the ticket the topic `topic` as [`set_topic`] does, by accepting a proposal, recorded as
/// accepted with it; only while the ticket has none: one that got a topic meanwhile keeps it.
pub async fn accept_topic(
    db: &PgPool,
    number: i64,
    topic: Uuid,
    accepting: Accepting,
) -> Result<()> {
    write_topic(db, number, Some(topic), Some(accepting)).await
}

/// Writes the ticket's topic, by hand or by accepting a proposal, which is refused when the ticket
/// has one.
async fn write_topic(
    db: &PgPool,
    number: i64,
    topic: Option<Uuid>,
    accepting: Option<Accepting>,
) -> Result<()> {
    let mut tx = db.begin().await?;
    if let Some(Accepting { agent, .. }) = &accepting {
        // Recording who accepts locks them: before the ticket, as deactivating them does.
        lock_agents(&mut tx, &[*agent]).await?;
    }
    let (ticket_id, state) = lock(&mut tx, number).await?;
    not_closed(state)?;
    if accepting.is_some() {
        let has_one: bool =
            sqlx::query_scalar("SELECT topic_id IS NOT NULL FROM tickets WHERE id = $1")
                .bind(ticket_id)
                .fetch_one(&mut *tx)
                .await?;
        if has_one {
            return already_has_a_topic();
        }
    }
    let updated = sqlx::query(
        "UPDATE tickets SET topic_id = $2, updated_at = now(), worked_on_by_agent = true
         WHERE id = $1",
    )
    .bind(ticket_id)
    .bind(topic)
    .execute(&mut *tx)
    .await;
    if let Err(e) = updated {
        return topic_refused(db, tx, e, topic).await;
    }
    // After the ticket, as proposing a topic locks them. At most one topic proposal is open on a
    // ticket, so the one accepted leaves no other.
    match accepting {
        Some(Accepting { proposal, agent }) => {
            crate::proposals::topic_accepted(&mut tx, proposal, agent).await?;
        }
        None if topic.is_some() => crate::proposals::close_topic(&mut tx, ticket_id).await?,
        None => {}
    }
    tx.commit().await?;
    Ok(())
}

/// Refuses a topic, proposed or accepted, for a ticket that has one.
pub(crate) fn already_has_a_topic<T>() -> Result<T> {
    rule("the ticket already has a topic")
}

/// Puts into words the database's refusal `e` of the topic `topic` written on a ticket in `tx`,
/// which ends, the same whether the ticket is opened with it or given it afterwards: a topic that
/// does not exist is not found, and a retired one is refused by its path. Any other error stays as
/// it is.
async fn topic_refused<T>(
    db: &PgPool,
    tx: Transaction<'_, Postgres>,
    e: sqlx::Error,
    topic: Option<Uuid>,
) -> Result<T> {
    match e {
        sqlx::Error::Database(e) if e.constraint() == Some("tickets_topic_id_fkey") => {
            Err(Error::NotFound("topic"))
        }
        sqlx::Error::Database(e) if e.constraint() == Some("tickets_topic_not_retired") => {
            tx.rollback().await?;
            retired_topic(db, topic).await
        }
        e => Err(e.into()),
    }
}

/// Refuses the retired topic `topic` by its path, in the one sentence every way of giving a ticket
/// a topic answers: opening the ticket with it, giving it afterwards, by hand or by accepting a
/// proposal, and proposing it.
pub(crate) async fn retired_topic<T>(db: &PgPool, topic: Option<Uuid>) -> Result<T> {
    rule(format!(
        "the topic {} is retired and is given to no more tickets: choose another one",
        crate::topics::path_of(db, topic).await?
    ))
}

/// Records that a ticket was opened, for the add-ons registered for `ticket.opened`.
pub async fn emit_opened(tx: &mut Transaction<'_, Postgres>, number: i64) -> Result<()> {
    crate::addons::emit(
        tx,
        crate::addons::TICKET_OPENED,
        serde_json::json!({ "ticket_number": number }),
    )
    .await
}

/// The SQL condition that the message `$message` (its alias in the query), if it is on a ticket, is a
/// reply an agent sent on it: all that agents send there but announcements (see [`send`]). Expands to
/// a literal, to put into `concat!`.
macro_rules! is_a_reply {
    ($message:literal) => {
        concat!(
            $message,
            ".direction = 'outbound' AND ",
            $message,
            ".announcement_id IS NULL"
        )
    };
}
pub(crate) use is_a_reply;

/// The SQL condition that the message `m`, on a ticket within an agent's access, is shown to them.
/// `$narrowing` is the narrowing to that access and `$parent` whether the ticket is a parent, which
/// receives the answers of key requesters of every customer the failure affects. A limited agent
/// sees there only the messages of requesters of their customers: a sender who is nobody's
/// requester is never guessed, as in the inbox, and is for agents with access to all customers.
/// Expands to a literal, to put into `concat!`.
macro_rules! message_shown {
    ($narrowing:literal, $parent:literal) => {
        concat!(
            "(",
            $narrowing,
            "::uuid[] IS NULL OR m.direction = 'outbound' OR NOT ",
            $parent,
            " OR EXISTS (SELECT 1 FROM requester_addresses ra
                         JOIN requesters r ON r.id = ra.requester_id
                         WHERE ra.address = m.from_address AND r.customer_id = ANY(",
            $narrowing,
            ")))"
        )
    };
}
pub(crate) use message_shown;

/// Fails as the ticket not found unless it exists and its customer is within `access`: for an
/// agent, a ticket of a customer outside their access does not exist. Checked before anything is
/// read or done on the ticket for them. Nothing is read for access to all customers, so that what
/// is done answers as before, a refusal of the role first.
pub async fn require_within(
    db: impl PgExecutor<'_>,
    number: i64,
    access: &CustomerAccess,
) -> Result<()> {
    if access.is_all() {
        return Ok(());
    }
    let customer: Uuid = sqlx::query_scalar("SELECT customer_id FROM tickets WHERE number = $1")
        .bind(number)
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("ticket"))?;
    access.require_customer(customer, "ticket")
}

/// The ticket's id and state, locked for the rest of the transaction.
pub(crate) async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    number: i64,
) -> Result<(Uuid, TicketState)> {
    sqlx::query_as("SELECT id, state FROM tickets WHERE number = $1 FOR UPDATE")
        .bind(number)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(Error::NotFound("ticket"))
}

/// [`lock`], for an agent locked just before with the customer access `access`: a ticket of a
/// customer outside it is not found, as one that moved there or a customer they lost meanwhile.
async fn lock_within(
    tx: &mut Transaction<'_, Postgres>,
    number: i64,
    access: &CustomerAccess,
) -> Result<(Uuid, TicketState)> {
    let locked = lock(tx, number).await?;
    require_within(&mut **tx, number, access).await?;
    Ok(locked)
}

/// Locks every ticket of the requester, by number as every change that takes several does, still
/// letting what is written meanwhile refer to them.
pub(crate) async fn lock_of_requester(
    tx: &mut Transaction<'_, Postgres>,
    requester: Uuid,
) -> Result<()> {
    sqlx::query("SELECT 1 FROM tickets WHERE requester_id = $1 ORDER BY number FOR NO KEY UPDATE")
        .bind(requester)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The refusal of a change to a ticket that is no longer as it was read before it was locked.
const JUST_CHANGED: &str = "the ticket has just changed; reload and try again";

pub(crate) fn not_closed(state: TicketState) -> Result<()> {
    if state == TicketState::Closed {
        return rule("the ticket is closed; a closed ticket cannot change");
    }
    Ok(())
}

/// Records that an agent has worked on the ticket by changing it by hand; it stays so. The
/// database records it by itself for an assignee and for what agents write on the ticket (see
/// `worked_on_by_agent` in [`TicketDetail`]). A change that writes the ticket anyway records it
/// there, as a ticket is written once (`advisory_locks`, "The order of locks").
pub(crate) async fn worked_on(tx: &mut Transaction<'_, Postgres>, ticket: Uuid) -> Result<()> {
    sqlx::query("UPDATE tickets SET worked_on_by_agent = true WHERE id = $1")
        .bind(ticket)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Who writes a note: an agent or an add-on.
#[derive(Debug, Clone, Copy)]
pub enum NoteAuthor {
    Agent(Uuid),
    Addon(Uuid),
}

/// What only an agent with access to all customers can do, completing "only an agent with access
/// to all customers can …".
pub(crate) const NOTE_ON_A_PARENT: &str = "write internal notes on a parent ticket";

/// Adds an internal note by an agent, closed tickets included, and clears their draft there.
pub async fn add_note(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    author: Uuid,
    body: &str,
) -> Result<Uuid> {
    write_note(db, clock, number, NoteAuthor::Agent(author), body, None).await
}

/// Resolves a ticket with nobody to reply to, or any where the help desk sends no `mail`, with its
/// solution written in the internal note `body`: both or neither. A ticket whose requester can be
/// replied to is refused, as its solution is a reply, and so is a closed one. One that is resolved
/// already only gets the note.
pub async fn resolve_with_note(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    author: Uuid,
    body: &str,
    mail: OutgoingMail,
) -> Result<Uuid> {
    write_note(
        db,
        clock,
        number,
        NoteAuthor::Agent(author),
        body,
        Some(mail),
    )
    .await
}

/// Adds an internal note to any ticket, closed ones too; an agent's draft there is cleared. An agent's
/// is also the solution the ticket is resolved with (see [`resolve_with_note`]) when
/// `resolving_where` says whether the help desk sends mail; with `None` the state stays as it is.
pub(crate) async fn write_note(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    author: NoteAuthor,
    body: &str,
    resolving_where: Option<OutgoingMail>,
) -> Result<Uuid> {
    let body = body.trim();
    if body.is_empty() && resolving_where.is_none() {
        return rule("a note cannot be empty");
    }
    let mut tx = db.begin().await?;
    let (ticket_id, state) = match author {
        NoteAuthor::Agent(agent) => {
            let access = crate::agents::lock_signed_in(&mut tx, agent).await?;
            let locked = lock_within(&mut tx, number, &access).await?;
            if crate::parents::is_parent(&mut *tx, number).await? {
                access.require_all(NOTE_ON_A_PARENT)?;
            }
            locked
        }
        NoteAuthor::Addon(_) => lock(&mut tx, number).await?,
    };
    let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
    // Written before the note, which then finds nothing left to record on the ticket.
    match (author, resolving_where) {
        (NoteAuthor::Agent(agent), Some(mail)) => {
            not_closed(state)?;
            let (to, by) = (NewState::Resolved, Changer::Agent(agent));
            let written = if body.is_empty() {
                Written::Nothing(mail)
            } else {
                Written::Note(mail)
            };
            change_state(&mut tx, ticket_id, to, by, written, at).await?;
            if body.is_empty() {
                return rule("a note cannot be empty");
            }
        }
        _ => {
            sqlx::query(
                "UPDATE tickets SET updated_at = now(),
                        worked_on_by_agent = worked_on_by_agent OR $2
                 WHERE id = $1",
            )
            .bind(ticket_id)
            .bind(matches!(author, NoteAuthor::Agent(_)))
            .execute(&mut *tx)
            .await?;
        }
    }
    let id = insert_note(&mut tx, ticket_id, author, body, at).await?;
    if let NoteAuthor::Agent(agent) = author {
        crate::drafts::clear(&mut tx, ticket_id, agent).await?;
    }
    tx.commit().await?;
    Ok(id)
}

/// Writes the note `body`, already trimmed and not empty, on the ticket at the instant `at`, that of
/// its opening or a later one (`ticket_history::instant_on`).
pub(crate) async fn insert_note(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    author: NoteAuthor,
    body: &str,
    at: OffsetDateTime,
) -> Result<Uuid> {
    let (agent, addon) = match author {
        NoteAuthor::Agent(agent) => (Some(agent), None),
        NoteAuthor::Addon(addon) => (None, Some(addon)),
    };
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO notes (id, ticket_id, author_id, addon_id, body, created_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(id)
    .bind(ticket)
    .bind(agent)
    .bind(addon)
    .bind(body)
    .bind(at)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// The agent `agent` moves the ticket to `state` or, on a waiting ticket put in Waiting again,
/// changes what it waits for. An intervention is not agreed for a day that is past by the
/// installation's time zone; today is not past. Nothing is written with the change, so a ticket is
/// not resolved here: [`reply`] and [`resolve_with_note`] do.
pub async fn set_state(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    state: NewState,
    agent: Uuid,
    mail: OutgoingMail,
) -> Result<()> {
    let written = Written::Nothing(mail);
    move_by_hand(db, clock, number, state, agent, false, written).await
}

/// As [`set_state`], but a ticket that waits no longer stays as it is, and the change is refused: a
/// message that reopened it meanwhile is not undone with it.
pub async fn set_state_if_waiting(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    state: NewState,
    agent: Uuid,
    mail: OutgoingMail,
) -> Result<()> {
    let written = Written::Nothing(mail);
    move_by_hand(db, clock, number, state, agent, true, written).await
}

/// As [`set_state`], as it was before the solution was asked for.
#[cfg(test)]
pub async fn set_state_as_before(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    state: NewState,
    agent: Uuid,
) -> Result<()> {
    let written = Written::AsBefore;
    move_by_hand(db, clock, number, state, agent, false, written).await
}

async fn move_by_hand(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    state: NewState,
    agent: Uuid,
    only_if_waiting: bool,
    written: Written,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let access = crate::agents::lock_signed_in(&mut tx, agent).await?;
    let (ticket_id, current) = lock_within(&mut tx, number, &access).await?;
    // A closed ticket waits no longer either, and is refused as any other that does not.
    if only_if_waiting && current != TicketState::Waiting {
        return Err(WaitingRefused::NotWaiting.into());
    }
    not_closed(current)?;
    if let NewState::Waiting(Waiting::AgreedIntervention(date)) = state
        && date < crate::slas::today(&mut *tx, clock.now()).await?
    {
        return Err(WaitingRefused::PastDate.into());
    }
    let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
    let by = Changer::Agent(agent);
    change_state(&mut tx, ticket_id, state, by, written, at).await?;
    tx.commit().await?;
    Ok(())
}

/// The data of `ticket.state_changed`.
#[derive(Serialize, ToSchema)]
pub struct TicketStateChanged {
    pub ticket_number: i64,
    /// The state the ticket left.
    pub old_state: TicketState,
    /// The state the ticket is in now; never the old one.
    pub new_state: TicketState,
    pub changed_by: StateChangedBy,
    /// Why the ticket waits, when `new_state` is `waiting`; left out with any other. More reasons
    /// may come.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_reason: Option<WaitingReason>,
    /// The day the intervention the ticket waits for is agreed for, as year, month and day, with
    /// the reason `agreed_intervention`; left out with any other.
    #[serde(
        serialize_with = "agreed_date_as_written",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>, format = Date)]
    pub agreed_date: Option<Date>,
    /// Your ticket reference, when you opened the ticket with one; never sent to other
    /// add-ons. The core adds it as it delivers the event and does not keep it in the event.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// Who or what changed a ticket's state. More kinds may come: read `kind` and skip the ones you
/// do not know.
#[derive(Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StateChangedBy {
    /// An agent: by hand, with a reply, by attaching an inbox message to the ticket, or by
    /// resolving the children of a parent ticket.
    Agent { agent: Party },
    /// A received message that joined the ticket and reopened it; `message.received` carries the
    /// same `message_id`. Its sender is not always the ticket's requester.
    Message { message_id: Uuid },
    /// An add-on, by name, that resolved a ticket it opened.
    Addon { addon: String },
}

/// Moves the ticket to `to`, which counts as an update, with its waiting reason, which a ticket has
/// only while it waits. When its state changes, records it in the same transaction, in the ticket's
/// history and as `ticket.state_changed` for the add-ons registered for that event, and the turn it
/// is counts from then (`turn_since`). A waiting ticket that gets another reason or date changes in
/// that alone: its history records it, but the ticket waits since when it did and no add-on is told.
/// The ticket's deadlines follow its state (`ticket_deadlines::follow`). `at` is the instant of the
/// change (`ticket_history::instant_on`), and `written` what is written on the ticket with it: the
/// change is refused where `solution::judge` says so. Every change of a ticket's state goes through
/// here or [`reopen`]. The caller checks that the ticket is not closed and who may ask for the change.
pub(crate) async fn change_state(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    to: NewState,
    by: Changer,
    written: Written,
    at: OffsetDateTime,
) -> Result<Found> {
    move_state(tx, ticket, by, at, None, written, |_| to).await
}

/// The ticket as a change of its state found it.
pub(crate) struct Found {
    from: TicketState,
    /// Whether it has a requester with an address to reply to.
    reachable: bool,
}

/// Reopens a waiting or resolved ticket, as `message` joining it does; an open one stays open,
/// and the help desk owes the next step on it since the message was received, if it did not
/// already since later. The change is the message's own, or of the agent who attached it from
/// the inbox (`attached_by`), made at `at`. Counts as an update either way. The caller checks that
/// the ticket is not closed.
pub(crate) async fn reopen(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    message: Uuid,
    attached_by: Option<Uuid>,
    at: OffsetDateTime,
) -> Result<()> {
    let by = attached_by.map_or(Changer::Message(message), Changer::Agent);
    let to = |from| match from {
        TicketState::Closed => NewState::Closed,
        TicketState::Open | TicketState::Waiting | TicketState::Resolved => NewState::Open,
    };
    move_state(tx, ticket, by, at, Some(message), Written::Unasked, to).await?;
    Ok(())
}

async fn move_state(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    by: Changer,
    at: OffsetDateTime,
    joined: Option<Uuid>,
    written: Written,
    to: impl FnOnce(TicketState) -> NewState,
) -> Result<Found> {
    let (number, from, reachable): (i64, TicketState, bool) = sqlx::query_as(
        "SELECT number, state,
                EXISTS (SELECT 1 FROM requester_addresses a
                        WHERE a.requester_id = tickets.requester_id)
         FROM tickets WHERE id = $1 FOR UPDATE",
    )
    .bind(ticket)
    .fetch_one(&mut **tx)
    .await?;
    let new = to(from);
    solution::judge(by, from, new.state(), written, reachable)?;
    let found = Found { from, reachable };
    ticket_history::record(tx, &[ticket], NewValue::State(new), by, at).await?;
    let to = new.state();
    // In the one statement that writes the ticket (`advisory_locks`, "The order of locks"). A
    // change of state starts the turn at its instant; a message joining a ticket that stays open
    // starts it when the message was received, which for one attached from the inbox is earlier.
    sqlx::query(
        "UPDATE tickets SET state = $2, waiting_reason = $6, agreed_date = $7,
                updated_at = now(),
                worked_on_by_agent = worked_on_by_agent OR $3,
                turn_since = CASE
                    WHEN state <> $2 THEN $5
                    WHEN state = 'open' THEN greatest(
                        turn_since, (SELECT m.created_at FROM messages m WHERE m.id = $4))
                    ELSE turn_since
                END
         WHERE id = $1",
    )
    .bind(ticket)
    .bind(to)
    .bind(matches!(by, Changer::Agent(_)))
    .bind(joined)
    .bind(at)
    .bind(new.waiting().map(Waiting::reason))
    .bind(new.waiting().and_then(Waiting::agreed_date))
    .execute(&mut **tx)
    .await?;
    if from == to {
        return Ok(found);
    }
    ticket_deadlines::follow(tx, ticket, from, to, at).await?;
    if to == TicketState::Resolved && matches!(written, Written::Note(_)) {
        // Nobody is left to reply to, or no mail to reply by.
        ticket_deadlines::end_all(tx, ticket, at).await?;
    }
    let changed_by = match by {
        Changer::Agent(id) => {
            let name: String = sqlx::query_scalar("SELECT name FROM agents WHERE id = $1")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
            StateChangedBy::Agent {
                agent: Party { id, name },
            }
        }
        Changer::Message(message_id) => StateChangedBy::Message { message_id },
        Changer::Addon(id) => StateChangedBy::Addon {
            addon: sqlx::query_scalar("SELECT name FROM addons WHERE id = $1")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?,
        },
    };
    let data = TicketStateChanged {
        ticket_number: number,
        old_state: from,
        new_state: to,
        changed_by,
        waiting_reason: new.waiting().map(Waiting::reason),
        agreed_date: new.waiting().and_then(Waiting::agreed_date),
        reference: None,
    };
    crate::addons::emit(
        tx,
        crate::addons::TICKET_STATE_CHANGED,
        serde_json::to_value(data)?,
    )
    .await?;
    Ok(found)
}

/// A change of a ticket's assignee that an agent asks for.
#[derive(Debug, Clone, Copy)]
pub struct Assigning {
    /// Who the ticket was assigned to when `by` was found allowed to make the change.
    pub from: Option<Uuid>,
    pub to: Option<Uuid>,
    /// The agent who makes the change.
    pub by: Uuid,
}

/// Makes `to` the ticket's assignee, or leaves it to nobody when `None`. The assignee must be active
/// and have access to the ticket's customer; the refusal names no customer, and tells the caller only
/// what the choice of assignee lists anyway. A ticket that has `to` already is left as it is, and one
/// whose assignee is no longer `from` is refused: whether the agent may change it depends on that.
pub async fn assign(db: &PgPool, clock: &Clock, number: i64, assigning: Assigning) -> Result<()> {
    let Assigning {
        from,
        to: agent,
        by,
    } = assigning;
    let mut tx = db.begin().await?;
    // The assignees and who makes the change are locked before the ticket, as narrowing their customer
    // access and deactivating them lock them before their tickets: a change of theirs under way is
    // waited for and then read, and one that comes later finds the ticket assigned and unassigns it.
    // The one the ticket had is among them, as its history refers to them.
    let agents: Vec<Uuid> = [from, agent, Some(by)].into_iter().flatten().collect();
    lock_agents(&mut tx, &agents).await?;
    let access = crate::agents::lock_signed_in(&mut tx, by).await?;
    let (ticket_id, state) = lock_within(&mut tx, number, &access).await?;
    not_closed(state)?;
    if let Some(agent) = agent {
        let assignee: Option<(bool, bool)> = sqlx::query_as(concat!(
            "SELECT a.deactivated_at IS NULL, ",
            crate::customer_access::agent_has_ticket_customer!(),
            " FROM agents a, tickets t WHERE a.id = $1 AND t.id = $2"
        ))
        .bind(agent)
        .bind(ticket_id)
        .fetch_optional(&mut *tx)
        .await?;
        match assignee {
            None => return Err(Error::NotFound("agent")),
            Some((false, _)) => {
                return rule("the agent is deactivated: tickets cannot be assigned to them");
            }
            Some((true, false)) => {
                return rule(
                    "the agent has no access to the ticket's customer: a ticket is assigned only \
                     to an agent with access to its customer",
                );
            }
            Some((true, true)) => {}
        }
    }
    let now: Option<Uuid> = sqlx::query_scalar("SELECT assignee_id FROM tickets WHERE id = $1")
        .bind(ticket_id)
        .fetch_one(&mut *tx)
        .await?;
    if now == agent {
        return Ok(());
    }
    if now != from {
        return rule(JUST_CHANGED);
    }
    let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
    let to = NewAssignee::Asked { to: agent, by };
    ticket_history::record_assignee(&mut tx, &[ticket_id], to, at).await?;
    sqlx::query("UPDATE tickets SET assignee_id = $2, updated_at = now() WHERE id = $1")
        .bind(ticket_id)
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// What an agent replies on a ticket.
pub struct Reply<'a> {
    pub author: Uuid,
    pub body: &'a str,
    /// The state the ticket goes to; when that is Waiting, for the customer.
    pub then: TicketState,
    /// Whether the author's role lets them work tickets, which resolving or closing one needs.
    pub works: bool,
}

/// Queues a reply on the ticket and moves the ticket to `then`. It is sent by the outbox and
/// threads with the conversation, so that the answer comes back here.
///
/// On a ticket with a requester it goes to them, at the address they last wrote from on the
/// ticket; on a ticket they have not written on, `to` is the address the agent picked (see
/// [`crate::requesters::Recipient`]). On a ticket without a requester it goes to every key
/// requester of the ticket's customer, each at their contact address in a message of their own,
/// and the ticket stays without a requester; with none, the reply is refused. A reply that resolves
/// its ticket is its solution. Returns the queued messages.
pub async fn reply(
    db: &PgPool,
    clock: &Clock,
    sender: &Sender,
    number: i64,
    reply: &Reply<'_>,
    to: Option<&str>,
) -> Result<Vec<Uuid>> {
    let &Reply {
        author,
        body,
        then,
        works,
    } = reply;
    let body = body.trim();
    if body.is_empty() && then != TicketState::Resolved {
        return rule("a reply cannot be empty");
    }
    let mut tx = db.begin().await?;
    // Read before any lock: the key requesters are locked first, then the author, then the ticket.
    let read: Option<(Uuid, Option<Uuid>, TicketState)> =
        sqlx::query_as("SELECT customer_id, requester_id, state FROM tickets WHERE number = $1")
            .bind(number)
            .fetch_optional(&mut *tx)
            .await?;
    let (customer, requester, state) = read.ok_or(Error::NotFound("ticket"))?;
    not_closed(state)?;
    let keys = match requester {
        Some(_) => None,
        None => {
            if to.is_some_and(|to| !to.trim().is_empty()) {
                return rule(
                    "the ticket has no requester: the reply goes to every key requester of its customer, and no address is picked",
                );
            }
            Some(crate::key_requesters::to_reply_to(&mut tx, customer).await?)
        }
    };
    let access = crate::agents::lock_signed_in(&mut tx, author).await?;
    let (ticket_id, state) = lock_within(&mut tx, number, &access).await?;
    not_closed(state)?;
    // A reply on a resolved ticket can leave it so whoever writes it.
    if state != then && matches!(then, TicketState::Resolved | TicketState::Closed) && !works {
        return Err(crate::roles::not_allowed(Permission::WorkTickets));
    }
    // Without a requester the solution is kept as an internal note too (see `settle`).
    if requester.is_none()
        && then == TicketState::Resolved
        && state != TicketState::Resolved
        && crate::parents::is_parent(&mut *tx, number).await?
    {
        access.require_all(NOTE_ON_A_PARENT)?;
    }
    if body.is_empty() {
        // The change of state is refused for what is missing, unless the ticket is resolved already.
        let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
        let (to, by) = (NewState::Resolved, Changer::Agent(author));
        let nothing = Written::Nothing(OutgoingMail::Configured);
        change_state(&mut tx, ticket_id, to, by, nothing, at).await?;
        return rule("a reply cannot be empty");
    }
    let now: (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT customer_id, requester_id FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&mut *tx)
            .await?;
    if now != (customer, requester) {
        return rule(JUST_CHANGED);
    }
    let recipients = match keys {
        Some(keys) => keys.into_iter().map(|key| key.contact_address).collect(),
        None => {
            let recipient = crate::requesters::recipient(&mut tx, ticket_id)
                .await?
                .ok_or(Error::NotFound("requester"))?;
            vec![recipient.choose(to)?]
        }
    };
    let reply = Reply {
        author,
        body,
        then,
        works,
    };
    let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
    let queued = send(&mut tx, sender, ticket_id, &reply, &recipients, at).await?;
    tx.commit().await?;
    Ok(queued)
}

/// Queues `reply` on the ticket, trimmed already, to each of `recipients`, in a message of their
/// own threaded with the conversation, ends its first response deadline, moves the ticket to its
/// state and clears the author's draft there, all at the instant `at`
/// (`ticket_history::instant_on`). Every message an agent sends on a ticket goes through here, but
/// for announcements, which are no replies. Returns the queued messages. The author is locked by the
/// caller, before the ticket.
pub(crate) async fn send(
    tx: &mut Transaction<'_, Postgres>,
    sender: &Sender,
    ticket: Uuid,
    reply: &Reply<'_>,
    recipients: &[String],
    at: OffsetDateTime,
) -> Result<Vec<Uuid>> {
    let &Reply { author, body, .. } = reply;
    // Moved before the messages, which then find nothing left to record on the ticket.
    settle(tx, ticket, reply, Written::Reply, at).await?;
    let outgoing = Outgoing::on(tx, ticket, author, body, at).await?;
    let mut queued = Vec::new();
    for to in recipients {
        queued.push(outgoing.queue(tx, sender, to).await?);
    }
    crate::drafts::clear(tx, ticket, author).await?;
    Ok(queued)
}

/// Does to the ticket what `reply` does besides being sent. Written as a reply, it ends the first
/// response deadline; and the ticket moves to the reply's state. One that is resolved with a note, or
/// with nobody to reply to, keeps the solution as an internal note, also when key requesters are
/// written to.
pub(crate) async fn settle(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    reply: &Reply<'_>,
    written: Written,
    at: OffsetDateTime,
) -> Result<()> {
    if written == Written::Reply {
        // Before the ticket moves, which would end it as never replied to when the reply closes it.
        ticket_deadlines::end(tx, ticket, Kind::FirstResponse, at).await?;
    }
    let (to, by) = (
        NewState::after_a_reply(reply.then),
        Changer::Agent(reply.author),
    );
    let found = change_state(tx, ticket, to, by, written, at).await?;
    let resolved = to == NewState::Resolved && found.from != TicketState::Resolved;
    if resolved && (matches!(written, Written::Note(_)) || !found.reachable) {
        insert_note(tx, ticket, NoteAuthor::Agent(reply.author), reply.body, at).await?;
    }
    Ok(())
}

/// Keeps on the ticket the reply `reply`, which its requester got at `to` on another ticket of theirs,
/// in the message `sent_with`: a message of the ticket, with its own subject, that is never sent and
/// that no answer comes back to. The address is refused as [`Outgoing::queue`] refuses it.
pub(crate) async fn keep_sent_elsewhere(
    tx: &mut Transaction<'_, Postgres>,
    sender: &Sender,
    ticket: Uuid,
    reply: &Reply<'_>,
    to: &str,
    sent_with: Uuid,
    at: OffsetDateTime,
) -> Result<()> {
    let subject = subject_on(tx, ticket).await?;
    let kept = sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, from_name, to_address,
                               author_id, subject, body_text, sent_with, created_at)
         VALUES ($1, $2, 'outbound', $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(Uuid::new_v4())
    .bind(ticket)
    .bind(&sender.address)
    .bind(&sender.name)
    .bind(to)
    .bind(reply.author)
    .bind(subject)
    .bind(reply.body)
    .bind(sent_with)
    .bind(at)
    .execute(&mut **tx)
    .await;
    addressed(kept, to)
}

/// The subject of a reply on the ticket.
async fn subject_on(tx: &mut Transaction<'_, Postgres>, ticket: Uuid) -> sqlx::Result<String> {
    let (title, number): (String, i64) =
        sqlx::query_as("SELECT title, number FROM tickets WHERE id = $1")
            .bind(ticket)
            .fetch_one(&mut **tx)
            .await?;
    Ok(reply_subject(&title, number))
}

/// How a message to `to` was written: the database refuses a recipient who just stopped being the
/// ticket's requester or a key requester, which is a change the agent reloads for.
fn addressed(written: sqlx::Result<PgQueryResult>, to: &str) -> Result<()> {
    match written {
        // The check_violation the trigger raises on messages, and no other.
        Err(sqlx::Error::Database(e))
            if e.code().as_deref() == Some("23514")
                && e.message()
                    .contains("a message goes to the ticket's requester or to a key requester") =>
        {
            rule(format!(
                "the address {to} no longer belongs to the ticket's requester or a key \
                 requester of its customer; reload and try again"
            ))
        }
        Err(e) => Err(e.into()),
        Ok(_) => Ok(()),
    }
}

/// A message an agent sends on a ticket, before it has a recipient: it threads with the
/// conversation so far, answering the last message received (else the last one), an automatic one
/// only when there is no other; or, sent in an announcement from the ticket, it starts a
/// conversation of its own.
pub(crate) struct Outgoing<'a> {
    ticket: Uuid,
    author: Uuid,
    body: &'a str,
    subject: String,
    in_reply_to: Option<String>,
    references: Vec<String>,
    announcement: Option<Uuid>,
    /// Its instant, the same for every recipient: the portal tells by it the copies of one message
    /// from two messages.
    at: OffsetDateTime,
}

impl<'a> Outgoing<'a> {
    /// A message of the announcement `announcement` sent from `ticket`, under `subject`. It
    /// answers nothing: an announcement is not part of the ticket's conversation.
    pub(crate) fn announcing(
        ticket: Uuid,
        author: Uuid,
        body: &'a str,
        subject: String,
        announcement: Uuid,
        at: OffsetDateTime,
    ) -> Outgoing<'a> {
        Outgoing {
            ticket,
            author,
            body,
            subject,
            in_reply_to: None,
            references: Vec::new(),
            announcement: Some(announcement),
            at,
        }
    }

    pub(crate) async fn on(
        tx: &mut Transaction<'_, Postgres>,
        ticket: Uuid,
        author: Uuid,
        body: &'a str,
        at: OffsetDateTime,
    ) -> Result<Outgoing<'a>> {
        let subject = subject_on(tx, ticket).await?;
        // The conversation so far, newest last; announcements sent from the ticket are not part of
        // it. Automatic messages are taken only while there is room, so that however many there
        // are, what people wrote is there.
        #[derive(sqlx::FromRow)]
        struct Earlier {
            rfc_message_id: String,
            direction: Direction,
            automatic: bool,
            created_at: OffsetDateTime,
        }
        let mut messages: Vec<Earlier> = sqlx::query_as(
            "SELECT rfc_message_id, direction, automatic, created_at FROM messages
             WHERE ticket_id = $1 AND rfc_message_id IS NOT NULL AND announcement_id IS NULL
             ORDER BY automatic, created_at DESC LIMIT 20",
        )
        .bind(ticket)
        .fetch_all(&mut **tx)
        .await?;
        messages.sort_by_key(|m| m.created_at);
        let written = || messages.iter().rev().filter(|m| !m.automatic);
        let in_reply_to = written()
            .find(|m| m.direction == Direction::Inbound)
            .or_else(|| written().next())
            .or(messages.last())
            .map(|m| m.rfc_message_id.clone());
        Ok(Outgoing {
            ticket,
            author,
            body,
            subject,
            in_reply_to,
            references: messages.into_iter().map(|m| m.rfc_message_id).collect(),
            announcement: None,
            at,
        })
    }

    /// Puts the message to `to` in the outbox, as a message of its own; returns its id. The
    /// database refuses a recipient who is neither the ticket's requester nor a key requester of
    /// its customer at their contact address (nor, for an announcement, one of its recipients);
    /// one who just stopped being either is a change the agent reloads for.
    pub(crate) async fn queue(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        sender: &Sender,
        to: &str,
    ) -> Result<Uuid> {
        let id = Uuid::new_v4();
        let queued = sqlx::query(
            "INSERT INTO messages (id, ticket_id, direction, rfc_message_id, in_reply_to,
                                   \"references\", from_address, from_name, to_address, author_id,
                                   subject, body_text, announcement_id, created_at)
             VALUES ($1, $2, 'outbound', $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        )
        .bind(id)
        .bind(self.ticket)
        .bind(sender.new_message_id())
        .bind(&self.in_reply_to)
        .bind(&self.references)
        .bind(&sender.address)
        .bind(&sender.name)
        .bind(to)
        .bind(self.author)
        .bind(&self.subject)
        .bind(self.body)
        .bind(self.announcement)
        .bind(self.at)
        .execute(&mut **tx)
        .await;
        addressed(queued, to)?;
        Ok(id)
    }
}

/// A ticket an agent opens by hand.
#[derive(Deserialize, ToSchema)]
pub struct NewTicket {
    pub customer_id: Uuid,
    pub title: String,
    /// The requester's address; a new one is registered with the customer, and one of a requester
    /// who departed from another customer passes to a new requester. A departed requester of
    /// this customer is refused, and so is a new address outside the customer's mail domains, unless
    /// the agent has access to all customers. Omit it for planned work without a requester.
    pub requester_email: Option<String>,
    /// An internal note recording what was said, e.g. on the phone.
    pub note: Option<String>,
    /// Active assets of the customer the ticket is about, linked as it is opened, such as the asset
    /// whose page it is opened from: at most 100, each linked once. Opening tickets is enough to
    /// link them here.
    #[serde(default)]
    pub asset_ids: Vec<Uuid>,
    /// What the ticket is about, as setting its topic afterwards takes it: a topic of the list, at
    /// any level and not retired, those requesters do not see included. Omit it, or give null, for
    /// none. Opening tickets is enough to give it here.
    #[serde(default)]
    pub topic_id: Option<Uuid>,
    /// How soon it needs attention, from its opening: its deadlines are of this priority. Omit it,
    /// or give null, for normal; another one needs the permission to work tickets, as changing it
    /// afterwards does.
    #[serde(default)]
    pub priority: Option<Priority>,
}

/// Opens a ticket by hand, for example after a phone call (docs/domain-rules.md, "Incoming
/// messages"). With a requester's address, that requester is used or, if new, registered with
/// the customer; a departed requester, and an address that is a requester of another customer, are
/// refused, unless that requester departed from a customer within `access`: then the address
/// passes to the new requester. A refusal names the customer the address belongs to as `access`
/// lets the agent see it. A new address follows the rule of
/// `requesters::source_of`. The optional note records what was said. The ticket, its topic and the
/// assets it links are written together or not at all: an asset of another customer, or a retired
/// one, refuses the whole ticket, with a sentence naming it, and so does a retired topic; a topic
/// that does not exist is not found. Returns the ticket's number.
pub async fn open(
    db: &PgPool,
    clock: &Clock,
    new: &NewTicket,
    author: Uuid,
    access: &CustomerAccess,
) -> Result<i64> {
    let customer = new.customer_id;
    let title = new.title.trim();
    if title.is_empty() {
        return rule("a ticket needs a title");
    }
    let mut tx = db.begin().await?;
    crate::customers::share_for_ticket(&mut tx, customer).await?;
    let requester = match new
        .requester_email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        None => None,
        Some(email) => {
            let email = crate::requesters::clean_address(email)?;
            Some(crate::requesters::find_or_create(&mut tx, customer, &email, None, access).await?)
        }
    };
    // After the requester (`advisory_locks`, "The order of locks").
    crate::catalog::ensure_assets_fit(&mut tx, &new.asset_ids, customer).await?;
    let id = Uuid::new_v4();
    let at = clock.now();
    let opened = insert_opened(
        &mut tx,
        Opening {
            id,
            opener: Opener::Agent,
            customer,
            requester,
            title,
            priority: new.priority.unwrap_or(Priority::Normal),
            topic: new.topic_id,
            follows: None,
            at,
        },
    )
    .await;
    let number = match opened {
        Ok(number) => number,
        Err(e) => return topic_refused(db, tx, e, new.topic_id).await,
    };
    crate::catalog::link_on_opening(&mut tx, id, customer, &new.asset_ids).await?;
    emit_opened(&mut tx, number).await?;
    if let Some(note) = new.note.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        insert_note(&mut tx, id, NoteAuthor::Agent(author), note, at).await?;
    }
    tx.commit().await?;
    Ok(number)
}

/// What opens a ticket, which gives the ticket its origin.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Opener<'a> {
    /// A message received by e-mail, by itself or by an agent who sorts it from the inbox.
    Mail,
    /// A requester, in the portal.
    Portal,
    /// The add-on `id`, with the ticket reference it gave, if any.
    Addon {
        id: Uuid,
        reference: Option<&'a str>,
    },
    /// An agent, by hand.
    Agent,
}

/// A ticket being opened.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Opening<'a> {
    pub id: Uuid,
    pub opener: Opener<'a>,
    pub customer: Uuid,
    pub requester: Option<Uuid>,
    pub title: &'a str,
    pub priority: Priority,
    pub topic: Option<Uuid>,
    /// The closed ticket it follows, when a message written on that one opens it.
    pub follows: Option<Uuid>,
    /// When it is opened, by the core's clock: the same instant as what is written on it in the
    /// transaction that opens it. By that `ticket_reply_address` (migration 0061) knows the message
    /// that opened a ticket in the portal, whose address replies go to.
    pub at: OffsetDateTime,
}

/// Writes a ticket being opened, whatever opens it, once its customer, requester and assets are
/// locked; returns its number. The database refuses the topic as it does when the topic is set
/// afterwards, with the error given back for the caller to put into words; it locks the topic
/// last, after the assets, keeping the order of locks (`advisory_locks`). When it last changed is of
/// the database's clock, but never before its opening, which is of the core's.
///
/// Unless an add-on opens it, the ticket takes the SLA its customer has, as it reads now, with the
/// deadlines that gives it (`ticket_deadlines`). The SLA is read as the ticket is written, in one
/// statement and without a lock on the SLAs: a version never changes, so that whatever is done to
/// them at the same moment comes before the ticket or after it, and nothing that opens a ticket, a
/// received message above all, waits for it.
pub(crate) async fn insert_opened(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Opening<'_>,
) -> sqlx::Result<i64> {
    let (origin, addon, reference) = match ticket.opener {
        Opener::Mail => (TicketOrigin::Mail, None, None),
        Opener::Portal => (TicketOrigin::Portal, None, None),
        Opener::Addon { id, reference } => (TicketOrigin::Addon, Some(id), reference),
        Opener::Agent => (TicketOrigin::Agent, None, None),
    };
    let (number, sla_version): (i64, Option<Uuid>) = sqlx::query_as(concat!(
        "INSERT INTO tickets (id, origin, customer_id, requester_id, title, priority, topic_id,
                              follows_id, opened_by_addon_id, addon_reference,
                              created_at, turn_since, updated_at, sla_version_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11, greatest(now(), $11),
                 ",
        crate::customers::sla_version_taken!("$3", "$2"),
        ")
         RETURNING number, sla_version_id",
    ))
    .bind(ticket.id)
    .bind(origin)
    .bind(ticket.customer)
    .bind(ticket.requester)
    .bind(ticket.title)
    .bind(ticket.priority)
    .bind(ticket.topic)
    .bind(ticket.follows)
    .bind(addon)
    .bind(reference)
    .bind(ticket.at)
    .fetch_one(&mut **tx)
    .await?;
    if sla_version.is_some() {
        ticket_deadlines::start(tx, ticket.id, &Kind::ALL, ticket.at).await?;
    }
    Ok(number)
}

/// What happens to the ticket's requester when the ticket moves to another customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum RequesterMove {
    /// The requester was identified with the wrong customer: the requester moves too, and all of
    /// the requester's tickets with them.
    Move,
    /// The requester stays with the old customer and leaves this ticket.
    Remove,
}

/// What a move did.
#[derive(Debug, Serialize, ToSchema)]
pub struct Moved {
    /// How many tickets changed customer.
    pub moved: i64,
    /// How many asset and service links were removed because they did not fit the new customer.
    pub unlinked: i64,
}

/// Moves the ticket to another customer. A requester of the old customer either moves along,
/// taking all of their tickets (closed ones too, see [`crate::requesters::move_requester`]), or
/// leaves this ticket. Links that do not fit the new customer are removed, and so is the assignee
/// of a ticket that is not closed when they have no access to the new customer. A ticket whose
/// customer is outside `access`, the mover's, is not found, as it is read in the transaction: it
/// may have moved since the agent's request was checked. Nor is the ticket or the new customer
/// when the mover lost the customer meanwhile. The move is in the history of every ticket
/// that moves, made by `mover`. Each takes the new customer's SLA, or none, and its times start again
/// (`ticket_deadlines::start_again`).
pub async fn move_to_customer(
    db: &PgPool,
    clock: &Clock,
    number: i64,
    customer: Uuid,
    requester: RequesterMove,
    mover: Uuid,
    access: &CustomerAccess,
) -> Result<Moved> {
    let mut tx = db.begin().await?;
    // Read before any lock, as the ticket is among the last taken (`advisory_locks`, "The order of
    // locks"): after the customers, requester, key requester and assets a requester who moves
    // along takes ([`crate::requesters::lock_for_move`]), and after the assignees and the mover.
    let (ticket_id, state, current, requester_id): (Uuid, TicketState, Uuid, Option<Uuid>) =
        sqlx::query_as(
            "SELECT id, state, customer_id, requester_id FROM tickets WHERE number = $1",
        )
        .bind(number)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound("ticket"))?;
    access.require_customer(current, "ticket")?;
    not_closed(state)?;
    if current == customer {
        return rule("the ticket already belongs to this customer");
    }
    // The requester who moves along, if any.
    let moving = requester_id.filter(|_| requester == RequesterMove::Move);
    match moving {
        // Locks the requester's tickets and their assignees too.
        Some(moving) => {
            crate::requesters::lock_for_move(&mut tx, moving, customer, mover, access, "ticket")
                .await?;
        }
        None => {
            // The ticket and its history refer to them, which would take them after the ticket.
            crate::customers::lock_to_refer_to(&mut tx, &[current, customer]).await?;
            let access = lock_mover_and_assignees(&mut tx, mover, &[ticket_id]).await?;
            access.require_customer(current, "ticket")?;
            access.require_customer(customer, "customer")?;
        }
    }
    let (_, state) = lock(&mut tx, number).await?;
    let now: (Uuid, Option<Uuid>) =
        sqlx::query_as("SELECT customer_id, requester_id FROM tickets WHERE id = $1")
            .bind(ticket_id)
            .fetch_one(&mut *tx)
            .await?;
    // Moved out of the access while this move waited for the ticket: not found, before any refusal.
    access.require_customer(now.0, "ticket")?;
    not_closed(state)?;
    if now != (current, requester_id) {
        return rule(JUST_CHANGED);
    }
    hold_assignees(&mut tx, &[ticket_id]).await?;
    let moved = match moving {
        Some(moving) => {
            crate::requesters::move_requester(&mut tx, clock, moving, customer, mover).await?
        }
        None => {
            ensure_ticket_may_move_to(&mut tx, ticket_id, customer).await?;
            let unlinked = crate::catalog::unlink_for_move(&mut tx, &[ticket_id], customer).await?;
            let at = ticket_history::instant_on(&mut tx, ticket_id, clock).await?;
            let (to, by) = (NewValue::Customer(customer), Changer::Agent(mover));
            ticket_history::record(&mut tx, &[ticket_id], to, by, at).await?;
            sqlx::query(concat!(
                "UPDATE tickets t SET customer_id = $2, requester_id = NULL, updated_at = now(),
                        sla_version_id = ",
                crate::customers::sla_version_taken!("$2", "t.origin"),
                " WHERE t.id = $1"
            ))
            .bind(ticket_id)
            .bind(customer)
            .execute(&mut *tx)
            .await?;
            ticket_deadlines::start_again(&mut tx, ticket_id, at).await?;
            unassign_without_access(&mut tx, &[ticket_id], mover, at).await?;
            Moved { moved: 1, unlinked }
        }
    };
    worked_on(&mut tx, ticket_id).await?;
    tx.commit().await?;
    Ok(moved)
}

/// Takes the assignee off those of `tickets`, just moved to another customer, that are not closed
/// and whose assignee has no access to their customer now: a ticket is assigned only to an agent
/// with access to its customer, while a closed ticket never changes. The history says it after the
/// move, which `mover` makes at `at`. The assignees are locked ([`hold_assignees`]), so that the access
/// read here is never one that a narrowing under way is about to change.
pub(crate) async fn unassign_without_access(
    tx: &mut Transaction<'_, Postgres>,
    tickets: &[Uuid],
    mover: Uuid,
    at: OffsetDateTime,
) -> Result<()> {
    let losing: Vec<Uuid> = sqlx::query_scalar(concat!(
        "SELECT t.id FROM tickets t
         WHERE t.id = ANY($1) AND t.state <> 'closed' AND t.assignee_id IS NOT NULL
           AND NOT EXISTS (SELECT 1 FROM agents a WHERE a.id = t.assignee_id AND ",
        crate::customer_access::agent_has_ticket_customer!(),
        ")"
    ))
    .bind(tickets)
    .fetch_all(&mut **tx)
    .await?;
    let lost = NewAssignee::TicketMoved { by: mover };
    ticket_history::record_assignee(tx, &losing, lost, at).await?;
    sqlx::query("UPDATE tickets SET assignee_id = NULL WHERE id = ANY($1)")
        .bind(&losing)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Locks `agents` against changes of their customer access and their deactivation, which lock
/// them before their tickets (`agents::set_customer_access`, `agents::deactivate`), until the end
/// of the transaction, so that what is read of them stays true until it is acted on. Taken before
/// the tickets, in the same order.
pub(crate) async fn lock_agents(tx: &mut Transaction<'_, Postgres>, agents: &[Uuid]) -> Result<()> {
    sqlx::query("SELECT 1 FROM agents WHERE id = ANY($1) ORDER BY id FOR SHARE")
        .bind(agents)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The assignees of those of `tickets` that are not closed, whom a move to another customer may
/// take off them.
async fn assignees(tx: &mut Transaction<'_, Postgres>, tickets: &[Uuid]) -> Result<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT assignee_id FROM tickets
         WHERE id = ANY($1) AND state <> 'closed' AND assignee_id IS NOT NULL",
    )
    .bind(tickets)
    .fetch_all(&mut **tx)
    .await?)
}

/// Locks, before `tickets`, the agent `mover` who moves them to another customer and their
/// [`assignees`], all in the one order of agents; the mover's access as it is now, for the caller to
/// check both customers against.
pub(crate) async fn lock_mover_and_assignees(
    tx: &mut Transaction<'_, Postgres>,
    mover: Uuid,
    tickets: &[Uuid],
) -> Result<CustomerAccess> {
    let mut agents = assignees(tx, tickets).await?;
    agents.push(mover);
    lock_agents(tx, &agents).await?;
    crate::agents::lock_signed_in(tx, mover).await
}

/// Holds the [`assignees`] of `tickets`, just locked, that [`lock_mover_and_assignees`] locked before
/// them, and any given to one of them since. That one is not waited for, as whoever holds them may be
/// waiting for one of these tickets: the move is refused, before it writes anything.
pub(crate) async fn hold_assignees(
    tx: &mut Transaction<'_, Postgres>,
    tickets: &[Uuid],
) -> Result<()> {
    let assignees = assignees(tx, tickets).await?;
    let held: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM agents WHERE id = ANY($1) ORDER BY id FOR SHARE SKIP LOCKED",
    )
    .bind(&assignees)
    .fetch_all(&mut **tx)
    .await?;
    if held.len() < assignees.len() {
        return rule(JUST_CHANGED);
    }
    Ok(())
}

/// Guards a ticket moving alone: `customer` must exist and not be offboarded, and the ticket must
/// not be a parent ticket, which stays with the help desk's own organization.
async fn ensure_ticket_may_move_to(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    customer: Uuid,
) -> Result<()> {
    let offboarded: Option<bool> =
        sqlx::query_scalar("SELECT offboarded_at IS NOT NULL FROM customers WHERE id = $1")
            .bind(customer)
            .fetch_optional(&mut **tx)
            .await?;
    match offboarded {
        None => return Err(Error::NotFound("customer")),
        Some(true) => return rule("the customer is offboarded and gets no tickets"),
        Some(false) => {}
    }
    let parent: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE parent_id = $1)")
            .bind(ticket)
            .fetch_one(&mut **tx)
            .await?;
    if parent {
        return rule("a parent ticket stays with the help desk's own organization");
    }
    Ok(())
}

/// The sites each of `tickets` is at, by ticket, each list by name.
pub async fn sites<'e>(
    db: impl sqlx::PgExecutor<'e>,
    tickets: &[Uuid],
) -> Result<HashMap<Uuid, Vec<SiteRef>>> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT ts.ticket_id, s.id, s.name
         FROM ticket_sites ts
         JOIN sites s ON s.id = ts.site_id
         WHERE ts.ticket_id = ANY($1)
         ORDER BY lower(s.name), s.name, s.id",
    )
    .bind(tickets)
    .fetch_all(db)
    .await?;
    let mut sites: HashMap<Uuid, Vec<SiteRef>> = HashMap::new();
    for (ticket, id, name) in rows {
        sites.entry(ticket).or_default().push(SiteRef { id, name });
    }
    Ok(sites)
}

/// "Re: <title> [#<number>]", without stacking "Re:".
pub fn reply_subject(title: &str, number: i64) -> String {
    format!("Re: {}", ticket_subject(title, number))
}

/// "<title> [#<number>]": the subject of a message about the ticket, its title without a leading
/// "Re:" and tagged with its number.
pub(crate) fn ticket_subject(title: &str, number: i64) -> String {
    let bare = title
        .trim()
        .strip_prefix("Re:")
        .or_else(|| title.trim().strip_prefix("RE:"))
        .map(str::trim)
        .unwrap_or(title.trim());
    format!("{bare} [#{number}]")
}

/// A ticket as agents read it: with everything written on it, and what only they are given.
#[derive(Serialize, ToSchema)]
pub struct AgentTicket {
    #[serde(flatten)]
    detail: TicketDetail,
    /// How the ticket came to be.
    origin: TicketOrigin,
    /// What a waiting ticket waits for; none in any other state.
    waiting_reason: Option<WaitingReason>,
    /// The day the intervention the ticket waits for is agreed for, as year, month and day; none
    /// with any other reason.
    #[serde(serialize_with = "agreed_date_as_written")]
    #[schema(value_type = Option<String>, format = Date)]
    agreed_date: Option<Date>,
    /// Whether that day has come, by the installation's time zone: `today`, or `passed` from the day
    /// after it; null for a later day, and while the core does not know the time zone.
    agreed_date_reached: Option<AgreedDateReached>,
    /// Since when it is the turn the state says, as the ticket list gives it. On an open ticket,
    /// since when the help desk owes the next step: the last of its opening, its return to Open
    /// and the last message received on it, an automatic one that joined it by itself aside; an
    /// agent's reply does not change it. On a waiting ticket, since when it waits; on a resolved
    /// or closed one, when it was resolved or closed.
    #[serde(with = "time::serde::rfc3339")]
    turn_since: OffsetDateTime,
    /// The sites the ticket is at, as the ticket list gives them: those of the assets it links,
    /// else its requester's; a closed ticket stays at the sites it was at when it was closed. By
    /// name.
    sites: Vec<SiteRef>,
    /// The SLA the ticket took, as the ticket list gives it.
    sla: Option<TicketSla>,
    /// The ticket's deadlines, as the ticket list gives them.
    deadlines: Vec<TicketDeadline>,
    /// Whether the help desk sends mail, the same for every ticket: whether it has an address to send
    /// from. False, no reply can be sent, and every ticket is resolved with an internal note. True also
    /// while the mail server does not answer, or is not set, and replies wait to be sent.
    can_send_mail: bool,
}

/// A ticket with everything written on it.
#[derive(Serialize, ToSchema)]
pub struct TicketDetail {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
    pub state: TicketState,
    pub priority: Priority,
    /// What the ticket is about, from the list of topics; none until an agent gives it one.
    pub topic: Option<crate::topics::TicketTopic>,
    pub customer: TicketCustomer,
    pub requester: Option<Requester>,
    /// The key requesters of the ticket's customer. Without a requester, a reply on the ticket goes
    /// to each of them, at their contact address; with none either, it cannot be replied to. Given
    /// to agents only: add-ons never get it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_requesters: Option<Vec<crate::key_requesters::KeyRequester>>,
    pub assignee: Option<Party>,
    // Given to agents only, by `AgentTicket`, as what the ticket waits for is, which is read with
    // its state.
    #[serde(skip)]
    origin: TicketOrigin,
    #[serde(skip)]
    waiting_reason: Option<WaitingReason>,
    #[serde(skip)]
    agreed_date: Option<Date>,
    /// The add-on that opened the ticket, by name, when an add-on did; empty for a ticket an agent
    /// or a message opened.
    pub opened_by_addon: Option<String>,
    /// The display name that add-on gave, if any: agents read it in place of its name.
    pub opened_by_addon_display_name: Option<String>,
    /// Whether an agent has worked on the ticket: once they have been its assignee, written a
    /// reply, a note or an announcement on it, or changed it by hand (its state, even to the one it
    /// had, as when attaching an inbox message to it; its priority, topic, links or customer; a
    /// child attached to or detached from it, or it to or from a parent). It stays so, also once
    /// the agent is unassigned. Notes of add-ons and messages received do not count.
    pub worked_on_by_agent: bool,
    /// Assets of the ticket's customer the ticket is about.
    pub assets: Vec<crate::catalog::LinkedAsset>,
    /// Services of the help desk the ticket is about.
    pub services: Vec<crate::catalog::LinkedService>,
    /// The parent ticket tracking the failure this ticket is about, if any: by its number and title
    /// only when its customer is outside the agent's customer access.
    pub parent: Option<crate::parents::ParentTicket>,
    /// The customers' tickets about the failure this ticket tracks, those of the customers within
    /// the agent's customer access.
    pub children: Vec<crate::parents::RelatedTicket>,
    /// Whether the ticket is a parent: it has children or sent announcements, also when none of its
    /// children is within the agent's customer access. A limited agent neither sees nor writes
    /// internal notes on a parent.
    pub is_parent: bool,
    /// The closed ticket a message, by e-mail or written in the portal, was on when it opened this
    /// one, or when an agent opened this one from it in the inbox; empty for a ticket opened any
    /// other way.
    pub follows: Option<FollowedTicket>,
    /// The tickets that follow this one, newest first; outside the agent's customer access, by
    /// number only.
    pub followed_by: Vec<FollowedTicket>,
    /// Open proposals of add-ons such as the Assistant.
    pub proposals: Vec<crate::proposals::ProposalView>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    // Read with the state it goes with, and given to agents only, by `AgentTicket`.
    #[serde(skip)]
    turn_since: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Messages, notes, announcements and remote sessions opened from the ticket, oldest first.
    pub timeline: Vec<TimelineEntry>,
}

/// The SQL expression for the title of the ticket `$ticket` (its alias in the query) as an agent
/// reads it on another ticket or in the inbox: null when the customer it has now, which may have
/// changed since, is outside the agent's customer access, whose `narrowing` is `$2`. Expands to a
/// literal, to put into `concat!`.
macro_rules! title_within_access {
    ($ticket:literal) => {
        concat!(
            "CASE WHEN $2::uuid[] IS NULL OR ",
            $ticket,
            ".customer_id = ANY($2) THEN ",
            $ticket,
            ".title END"
        )
    };
}
pub(crate) use title_within_access;

/// The closed ticket a ticket follows, or that a message waiting in the inbox answers, or a ticket
/// that follows a closed one, or the one a reply was sent on. An agent without access to its customer,
/// such as when it was moved since or is another customer's, sees its number only, and cannot open it.
#[derive(Serialize, Deserialize, ToSchema, sqlx::FromRow)]
pub struct FollowedTicket {
    pub number: i64,
    /// Empty when the ticket's customer is outside the agent's customer access.
    pub title: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct Party {
    pub id: Uuid,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct TicketCustomer {
    pub id: Uuid,
    pub name: String,
    /// Whether this is the help desk's own organization.
    pub is_help_desk: bool,
}

#[derive(Serialize, ToSchema)]
pub struct Requester {
    pub id: Uuid,
    /// The address that stands for the requester on this ticket, where a reply goes: the one they
    /// last wrote from on it, else the one an agent last picked there, else the first they
    /// registered. Empty for a departed requester whose addresses have all passed to others.
    pub email: String,
    /// All the requester's addresses, the first registered first.
    pub addresses: Vec<String>,
    /// The address the requester last wrote from by e-mail on this ticket or, until then, opened it
    /// with in the portal, where a reply goes. Empty when they have done neither: a reply then
    /// goes to the address the agent picks.
    pub reply_to: Option<String>,
    /// On a ticket the requester has not written on, the address an agent picked for the last
    /// reply there: the next reply goes there too unless the agent picks another.
    pub last_picked: Option<String>,
    pub name: Option<String>,
    /// How many tickets the requester has, this one included.
    pub ticket_count: i64,
    /// The requester has left their customer: their messages wait in the inbox.
    pub departed: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TimelineEntry {
    /// An e-mail received from, or sent to, the requester.
    Message(MessageEntry),
    /// An internal remark, seen only by agents.
    Note(NoteEntry),
    /// An announcement sent from a parent ticket to the key requesters of the customers the
    /// failure affects, with its recipients of the customers within the agent's customer access,
    /// and for a limited agent only when it reached one of them. On a child, also its parent's
    /// announcements that the child's customer's key requesters received, with those recipients
    /// only.
    Announcement(crate::announcements::Announcement),
    /// A remote session an agent opened from the ticket, on one of its assets.
    #[serde(rename = "remote_session")]
    RemoteSession(crate::remote_access::RemoteSessionEntry),
}

/// Whether the help desk received a message or sent it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Direction {
    Inbound,
    Outbound,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct MessageEntry {
    pub id: Uuid,
    pub direction: Direction,
    pub from_address: String,
    pub from_name: Option<String>,
    pub to_address: Option<String>,
    /// The agent who wrote an outbound message.
    pub author_name: Option<String>,
    pub subject: String,
    pub body_text: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// When an outbound message left; empty while it waits in the outbox.
    #[serde(with = "time::serde::rfc3339::option")]
    pub sent_at: Option<OffsetDateTime>,
    /// Why the last attempt to send it failed.
    pub last_error: Option<String>,
    /// The outbox stopped trying: the message will not be sent.
    pub gave_up: bool,
    /// The other ticket it was sent on, for the solution given to several children of one parent
    /// whose requester is the same person, who got it once.
    #[sqlx(json(nullable))]
    pub sent_on_ticket: Option<FollowedTicket>,
    /// The requester wrote it in the portal, signed in with `from_address`, rather than by e-mail.
    pub written_in_portal: bool,
    /// A mail system wrote it by itself, such as an out-of-office reply. One that joined the ticket
    /// it answers changed nothing else there; one an agent attached reopened it as any other.
    pub automatic: bool,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct NoteEntry {
    pub id: Uuid,
    /// The name of the agent who wrote it, or of the add-on.
    pub author_name: String,
    /// An add-on wrote it, not an agent.
    pub by_addon: bool,
    /// The display name the add-on that wrote it gave, if any: agents read it in place of
    /// `author_name`.
    pub addon_display_name: Option<String>,
    pub body: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The ticket as an agent with access to all customers sees it, without its remote sessions,
/// which add-ons, reading it so, are never given.
pub async fn detail_without_remote_sessions(db: &PgPool, number: i64) -> Result<TicketDetail> {
    detail_of(db, number, &CustomerAccess::All, None).await
}

/// The ticket as an agent with `access` sees it, the ticket's customer being within it: its
/// parent, children and announcements are narrowed to the access. Its remote sessions and its
/// deadlines read as they are at `now`, and `mail` is whether the help desk sends any.
pub async fn detail_within(
    db: &PgPool,
    number: i64,
    access: &CustomerAccess,
    now: OffsetDateTime,
    mail: OutgoingMail,
) -> Result<AgentTicket> {
    let detail = detail_of(db, number, access, Some(now)).await?;
    let id = [detail.id];
    let sites = sites(db, &id).await?.remove(&detail.id);
    let sla = crate::slas::of_tickets(db, &id).await?.remove(&detail.id);
    let deadlines = ticket_deadlines::of_tickets(db, &id, now).await?;
    let today = crate::slas::today_if_known(db, now).await?;
    Ok(AgentTicket {
        origin: detail.origin,
        waiting_reason: detail.waiting_reason,
        agreed_date: detail.agreed_date,
        agreed_date_reached: AgreedDateReached::on(detail.agreed_date, today),
        turn_since: detail.turn_since,
        sites: sites.unwrap_or_default(),
        sla,
        deadlines: deadlines.into_values().flatten().collect(),
        can_send_mail: mail == OutgoingMail::Configured,
        detail,
    })
}

/// The ticket as an agent with `access` sees it, with its remote sessions as they are at
/// `sessions_at`, or without them when there is none.
async fn detail_of(
    db: &PgPool,
    number: i64,
    access: &CustomerAccess,
    sessions_at: Option<OffsetDateTime>,
) -> Result<TicketDetail> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        title: String,
        state: TicketState,
        priority: Priority,
        topic_id: Option<Uuid>,
        customer_id: Uuid,
        customer_name: String,
        customer_is_help_desk: bool,
        requester_id: Option<Uuid>,
        requester_address: Option<String>,
        requester_name: Option<String>,
        requester_tickets: Option<i64>,
        requester_departed: Option<bool>,
        assignee_id: Option<Uuid>,
        assignee_name: Option<String>,
        origin: TicketOrigin,
        waiting_reason: Option<WaitingReason>,
        agreed_date: Option<Date>,
        opened_by_addon: Option<String>,
        opened_by_addon_display_name: Option<String>,
        worked_on_by_agent: bool,
        follows_number: Option<i64>,
        follows_title: Option<String>,
        created_at: OffsetDateTime,
        turn_since: OffsetDateTime,
        updated_at: OffsetDateTime,
    }
    // The ticket followed is judged by the customer it has now, which may since have moved out of
    // the agent's access, or never been within it.
    let row: Row = sqlx::query_as(concat!(
        "SELECT t.id, t.title, t.state, t.priority, t.topic_id, c.id AS customer_id,
                c.name AS customer_name, c.is_help_desk AS customer_is_help_desk,
                r.id AS requester_id, ticket_requester_address(t.id) AS requester_address,
                r.name AS requester_name,
                (SELECT count(*) FROM tickets o WHERE o.requester_id = r.id) AS requester_tickets,
                r.departed_at IS NOT NULL AS requester_departed,
                a.id AS assignee_id, a.name AS assignee_name, t.origin,
                t.waiting_reason, t.agreed_date,
                ad.name AS opened_by_addon, ad.display_name AS opened_by_addon_display_name,
                t.worked_on_by_agent,
                f.number AS follows_number, ",
        title_within_access!("f"),
        " AS follows_title,
                t.created_at, t.turn_since, t.updated_at
         FROM tickets t
         JOIN customers c ON c.id = t.customer_id
         LEFT JOIN requesters r ON r.id = t.requester_id
         LEFT JOIN agents a ON a.id = t.assignee_id
         LEFT JOIN addons ad ON ad.id = t.opened_by_addon_id
         LEFT JOIN tickets f ON f.id = t.follows_id
         WHERE t.number = $1",
    ))
    .bind(number)
    .bind(access.narrowing())
    .fetch_optional(db)
    .await?
    .ok_or(Error::NotFound("ticket"))?;

    // Judged as the ticket followed is: by the customer each has now.
    let followed_by: Vec<FollowedTicket> = sqlx::query_as(concat!(
        "SELECT t.number, ",
        title_within_access!("t"),
        " AS title
         FROM tickets t WHERE t.follows_id = $1
         ORDER BY t.created_at DESC, t.number DESC",
    ))
    .bind(row.id)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?;

    let is_parent = crate::parents::is_parent(db, number).await?;
    let messages: Vec<MessageEntry> = sqlx::query_as(concat!(
        "SELECT m.id, m.direction, m.from_address, m.from_name, m.to_address,
                a.name AS author_name, m.subject, m.body_text, m.created_at,
                coalesce(m.sent_at, s.sent_at) AS sent_at,
                coalesce(m.last_error, s.last_error) AS last_error,
                message_gave_up(m, $3) OR coalesce(message_gave_up(s, $3), false) AS gave_up,
                CASE WHEN o.id IS NOT NULL THEN jsonb_build_object('number', o.number, 'title', ",
        title_within_access!("o"),
        ") END AS sent_on_ticket, m.written_in_portal, m.automatic
         FROM messages m LEFT JOIN agents a ON a.id = m.author_id
         LEFT JOIN messages s ON s.id = m.sent_with LEFT JOIN tickets o ON o.id = s.ticket_id
         WHERE m.ticket_id = $1 AND m.announcement_id IS NULL
           AND ",
        message_shown!("$2", "$4")
    ))
    .bind(row.id)
    .bind(access.narrowing())
    .bind(crate::outbound::MAX_ATTEMPTS)
    .bind(is_parent)
    .fetch_all(db)
    .await?;
    // Notes on a parent are about every customer the failure affects, and belong to none of them:
    // a limited agent sees none there.
    let notes: Vec<NoteEntry> = sqlx::query_as(
        "SELECT n.id, coalesce(a.name, ad.name) AS author_name, n.addon_id IS NOT NULL AS by_addon,
                ad.display_name AS addon_display_name, n.body, n.created_at
         FROM notes n
         LEFT JOIN agents a ON a.id = n.author_id
         LEFT JOIN addons ad ON ad.id = n.addon_id
         WHERE n.ticket_id = $1 AND ($2::uuid[] IS NULL OR NOT $3)",
    )
    .bind(row.id)
    .bind(access.narrowing())
    .bind(is_parent)
    .fetch_all(db)
    .await?;
    // An announcement's messages are listed as the announcement, with its recipients.
    let announcements = crate::announcements::of_ticket(db, row.id, access).await?;
    let remote_sessions = match sessions_at {
        Some(now) => crate::remote_access::of_ticket(db, row.id, access, now).await?,
        None => Vec::new(),
    };
    let mut timeline: Vec<(OffsetDateTime, TimelineEntry)> = messages
        .into_iter()
        .map(|m| (m.created_at, TimelineEntry::Message(m)))
        .chain(
            notes
                .into_iter()
                .map(|n| (n.created_at, TimelineEntry::Note(n))),
        )
        .chain(
            announcements
                .into_iter()
                .map(|a| (a.created_at, TimelineEntry::Announcement(a))),
        )
        .chain(
            remote_sessions
                .into_iter()
                .map(|s| (s.started_at, TimelineEntry::RemoteSession(s))),
        )
        .collect();
    timeline.sort_by_key(|(at, _)| *at);
    let (assets, services) = crate::catalog::ticket_links(db, row.id).await?;
    let (parent, children) = crate::parents::related(db, row.id, access).await?;
    let proposals = crate::proposals::open_on_ticket(db, row.id, access).await?;
    let recipient = crate::requesters::recipient(&mut *db.acquire().await?, row.id).await?;
    let key_requesters = crate::key_requesters::of_customer(db, row.customer_id).await?;
    let topic = match row.topic_id {
        Some(id) => crate::topics::by_id(db).await?.remove(&id),
        None => None,
    };

    Ok(TicketDetail {
        id: row.id,
        number,
        title: row.title,
        state: row.state,
        priority: row.priority,
        topic,
        customer: TicketCustomer {
            id: row.customer_id,
            name: row.customer_name,
            is_help_desk: row.customer_is_help_desk,
        },
        requester: row
            .requester_id
            .zip(recipient)
            .map(|(id, recipient)| Requester {
                id,
                email: row.requester_address.unwrap_or_default(),
                addresses: recipient.addresses,
                last_picked: recipient
                    .last_picked
                    .filter(|_| recipient.wrote_from.is_none()),
                reply_to: recipient.wrote_from,
                name: row.requester_name,
                ticket_count: row.requester_tickets.unwrap_or(1),
                departed: row.requester_departed.unwrap_or(false),
            }),
        key_requesters: Some(key_requesters),
        assignee: row.assignee_id.map(|id| Party {
            id,
            name: row.assignee_name.unwrap_or_default(),
        }),
        origin: row.origin,
        waiting_reason: row.waiting_reason,
        agreed_date: row.agreed_date,
        opened_by_addon: row.opened_by_addon,
        opened_by_addon_display_name: row.opened_by_addon_display_name,
        worked_on_by_agent: row.worked_on_by_agent,
        assets,
        services,
        parent,
        children,
        is_parent,
        follows: row.follows_number.map(|number| FollowedTicket {
            number,
            title: row.follows_title,
        }),
        followed_by,
        proposals,
        created_at: row.created_at,
        turn_since: row.turn_since,
        updated_at: row.updated_at,
        timeline: timeline.into_iter().map(|(_, entry)| entry).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset_kinds::AssetKindIcon;

    use crate::error::Error;
    use crate::testing::{self, sender, state};

    #[sqlx::test]
    async fn a_reply_is_queued_threaded_and_moves_the_ticket(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let r = testing::requester(&db, c, "ada@brightfield.test").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, Some(r), "first@brightfield.test").await;

        reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: a,
                body: "Please restart it.",
                then: TicketState::Waiting,
                works: true,
            },
            None,
        )
        .await
        .unwrap();

        type Row = (
            String,
            String,
            Option<String>,
            Vec<String>,
            Option<OffsetDateTime>,
        );
        let (to, subject, in_reply_to, refs, sent): Row = sqlx::query_as(
            r#"SELECT to_address, subject, in_reply_to, "references", sent_at FROM messages
               WHERE direction = 'outbound'"#,
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(to, "ada@brightfield.test");
        assert_eq!(subject, format!("Re: Printer jams [#{n}]"));
        assert_eq!(in_reply_to.as_deref(), Some("first@brightfield.test"));
        assert_eq!(refs, vec!["first@brightfield.test"]);
        assert!(sent.is_none(), "queued, not sent");
        assert_eq!(state(&db, n).await, "waiting");
    }

    /// An agent moving a ticket, by hand or with a reply, records `ticket.state_changed` with the
    /// ticket, the state it left, the state it reached and the agent; a move to the state the
    /// ticket is in records nothing.
    #[sqlx::test]
    async fn an_agent_s_change_of_state_is_recorded_for_the_addons(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let r = testing::requester(&db, c, "ada@brightfield.test").await;
        let marco = testing::agent(&db, "marco@northgate.test").await;
        let lena = testing::agent(&db, "lena@northgate.test").await;
        let n = testing::ticket(&db, c, Some(r), "first@brightfield.test").await;
        let by = |agent: Uuid, name: &str| serde_json::json!({"kind": "agent", "agent": {"id": agent, "name": name}});

        let waiting = NewState::Waiting(Waiting::Customer);
        set_state(
            &db,
            &Clock::system(),
            n,
            waiting,
            marco,
            OutgoingMail::Configured,
        )
        .await
        .unwrap();
        set_state(
            &db,
            &Clock::system(),
            n,
            waiting,
            lena,
            OutgoingMail::Configured,
        )
        .await
        .unwrap();
        reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: lena,
                body: "Fixed.",
                then: TicketState::Resolved,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: lena,
                body: "Anything else?",
                then: TicketState::Resolved,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        set_state(
            &db,
            &Clock::system(),
            n,
            NewState::Closed,
            marco,
            OutgoingMail::Configured,
        )
        .await
        .unwrap();

        assert_eq!(
            testing::state_changes(&db).await,
            [
                serde_json::json!({"ticket_number": n, "old_state": "open",
                    "new_state": "waiting", "waiting_reason": "customer",
                    "changed_by": by(marco, "marco")}),
                serde_json::json!({"ticket_number": n, "old_state": "waiting",
                    "new_state": "resolved", "changed_by": by(lena, "lena")}),
                serde_json::json!({"ticket_number": n, "old_state": "resolved",
                    "new_state": "closed", "changed_by": by(marco, "marco")}),
            ]
        );
    }

    /// The database keeps `ticket.state_changed` to real changes, also when the code is bypassed:
    /// two different states, never from closed, and who changed it: an add-on only resolves, and the
    /// product changes none.
    #[sqlx::test]
    async fn the_database_records_only_real_changes_of_state(db: PgPool) {
        let insert = |data: serde_json::Value| {
            let db = db.clone();
            async move {
                sqlx::query(
                    "INSERT INTO events (id, kind, data) VALUES ($1, 'ticket.state_changed', $2)",
                )
                .bind(Uuid::new_v4())
                .bind(data)
                .execute(&db)
                .await
            }
        };
        let agent = serde_json::json!({"kind": "agent",
            "agent": {"id": Uuid::new_v4(), "name": "marco"}});
        let addon = serde_json::json!({"kind": "addon", "addon": "watchtower"});
        let product = serde_json::json!({"kind": "product"});
        let change = |old: &str, new: &str, by: &serde_json::Value| {
            serde_json::json!({"ticket_number": 7, "old_state": old, "new_state": new,
                "changed_by": by})
        };
        let refused = [
            change("waiting", "waiting", &agent),
            change("closed", "open", &agent),
            change("open", "pending", &agent),
            change("open", "waiting", &serde_json::json!({"kind": "requester"})),
            serde_json::json!({"ticket_number": 7, "old_state": "open", "new_state": "waiting"}),
            serde_json::json!({"old_state": "open", "new_state": "waiting", "changed_by": agent}),
            // An add-on only resolves, and is named.
            change("open", "waiting", &addon),
            change("resolved", "closed", &addon),
            change("open", "resolved", &serde_json::json!({"kind": "addon"})),
            // No ticket changes state by itself.
            change("waiting", "open", &product),
        ];
        for data in refused {
            assert!(insert(data.clone()).await.is_err(), "{data}");
        }
        insert(change("open", "closed", &agent)).await.unwrap();
        insert(change(
            "resolved",
            "open",
            &serde_json::json!({"kind": "message", "message_id": Uuid::new_v4()}),
        ))
        .await
        .unwrap();
        insert(change("waiting", "resolved", &addon)).await.unwrap();
    }

    /// The outbound messages on the ticket: to whom, oldest first.
    async fn sent_to(db: &PgPool, number: i64) -> Vec<String> {
        detail_without_remote_sessions(db, number)
            .await
            .unwrap()
            .timeline
            .into_iter()
            .filter_map(|entry| match entry {
                TimelineEntry::Message(m) if m.direction == Direction::Outbound => m.to_address,
                _ => None,
            })
            .collect()
    }

    #[sqlx::test]
    async fn a_ticket_with_neither_requester_nor_key_requesters_cannot_be_replied_to(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
        crate::key_requesters::mark(&db, ivo, None).await.unwrap();
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "first@brightfield.test").await;
        let Err(Error::Rule(why)) = reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: a,
                body: "Hello",
                then: TicketState::Waiting,
                works: true,
            },
            None,
        )
        .await
        else {
            panic!("a reply to nobody");
        };
        assert!(why.contains("key requester"), "{why}");
        assert_eq!(sent_to(&db, n).await, Vec::<String>::new());
    }

    /// On a ticket without a requester, a reply goes to every key requester of the ticket's
    /// customer, each at their contact address and in a message of their own; the ticket stays
    /// without a requester.
    #[sqlx::test]
    async fn a_reply_without_a_requester_goes_to_every_key_requester(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        crate::requesters::add_address(&db, ada, "ada@home.test", &CustomerAccess::All)
            .await
            .unwrap();
        let lena = testing::requester(&db, c, "lena@brightfield.test").await;
        testing::requester(&db, c, "nora@brightfield.test").await;
        let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
        for (key, contact) in [(ada, Some("ada@home.test")), (lena, None), (ivo, None)] {
            crate::key_requesters::mark(&db, key, contact)
                .await
                .unwrap();
        }
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "first@brightfield.test").await;

        let Err(Error::Rule(_)) = reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: a,
                body: "Hello",
                then: TicketState::Waiting,
                works: true,
            },
            Some("ada@brightfield.test"),
        )
        .await
        else {
            panic!("an address was picked among the key requesters");
        };
        reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: a,
                body: "We are on it.",
                then: TicketState::Waiting,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        let mut to = sent_to(&db, n).await;
        to.sort();
        assert_eq!(to, ["ada@home.test", "lena@brightfield.test"]);
        let ticket = detail_without_remote_sessions(&db, n).await.unwrap();
        assert!(ticket.requester.is_none());
        assert_eq!(ticket.state, TicketState::Waiting);
    }

    #[sqlx::test]
    async fn a_closed_ticket_never_changes(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let r = testing::requester(&db, c, "ada@brightfield.test").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, Some(r), "first@brightfield.test").await;
        testing::set_state(&db, n, TicketState::Closed)
            .await
            .unwrap();

        assert!(matches!(
            testing::set_state(&db, n, TicketState::Open).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            testing::assign(&db, n, Some(a)).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            reply(
                &db,
                &Clock::system(),
                &sender(),
                n,
                &Reply {
                    author: a,
                    body: "Hi",
                    then: TicketState::Waiting,
                    works: true,
                },
                None
            )
            .await,
            Err(Error::Rule(_))
        ));
        assert_eq!(state(&db, n).await, "closed");
    }

    #[sqlx::test]
    async fn notes_and_messages_come_back_in_order(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let r = testing::requester(&db, c, "ada@brightfield.test").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, Some(r), "first@brightfield.test").await;
        add_note(&db, &Clock::system(), n, a, "Probably the fuser.")
            .await
            .unwrap();
        reply(
            &db,
            &Clock::system(),
            &sender(),
            n,
            &Reply {
                author: a,
                body: "We will look at it.",
                then: TicketState::Open,
                works: true,
            },
            None,
        )
        .await
        .unwrap();
        testing::assign(&db, n, Some(a)).await.unwrap();

        let ticket = detail_without_remote_sessions(&db, n).await.unwrap();
        let kinds: Vec<&str> = ticket
            .timeline
            .iter()
            .map(|e| match e {
                TimelineEntry::Message(m) if m.direction == Direction::Inbound => "in",
                TimelineEntry::Message(_) => "out",
                TimelineEntry::Note(_) => "note",
                TimelineEntry::Announcement(_) => "announcement",
                TimelineEntry::RemoteSession(_) => "remote session",
            })
            .collect();
        assert_eq!(kinds, ["in", "note", "out"]);
        assert_eq!(ticket.assignee.map(|p| p.id), Some(a));
        assert_eq!(
            ticket.requester.map(|r| r.email).as_deref(),
            Some("ada@brightfield.test")
        );
        assert!(matches!(
            detail_without_remote_sessions(&db, 9999).await,
            Err(Error::NotFound(_))
        ));
    }

    #[sqlx::test]
    async fn moving_the_requester_takes_all_their_tickets(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let r = testing::requester(&db, brightfield, "luca.bassi@mail.test").await;
        let first = testing::ticket(&db, brightfield, Some(r), "l1@mail.test").await;
        let second = testing::ticket(&db, brightfield, Some(r), "l2@mail.test").await;
        testing::set_state(&db, second, TicketState::Closed)
            .await
            .unwrap();
        let other = testing::ticket(&db, brightfield, None, "o1@brightfield.test").await;

        let moved = move_to_customer(
            &db,
            &Clock::system(),
            first,
            harbor,
            RequesterMove::Move,
            testing::desk(&db).await,
            &CustomerAccess::All,
        )
        .await
        .unwrap();
        assert_eq!(moved.moved, 2);
        let customer_of = |n: i64| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, Uuid>("SELECT customer_id FROM tickets WHERE number = $1")
                    .bind(n)
                    .fetch_one(&db)
                    .await
                    .unwrap()
            }
        };
        assert_eq!(customer_of(first).await, harbor);
        assert_eq!(
            customer_of(second).await,
            harbor,
            "closed tickets follow too"
        );
        assert_eq!(
            customer_of(other).await,
            brightfield,
            "other requesters' tickets stay"
        );
    }

    #[sqlx::test]
    async fn removing_the_requester_moves_only_this_ticket(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let r = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        let first = testing::ticket(&db, brightfield, Some(r), "a1@brightfield.test").await;
        let second = testing::ticket(&db, brightfield, Some(r), "a2@brightfield.test").await;

        assert_eq!(
            move_to_customer(
                &db,
                &Clock::system(),
                first,
                harbor,
                RequesterMove::Remove,
                testing::desk(&db).await,
                &CustomerAccess::All
            )
            .await
            .unwrap()
            .moved,
            1
        );
        let ticket = detail_without_remote_sessions(&db, first).await.unwrap();
        assert_eq!(ticket.customer.id, harbor);
        assert!(ticket.requester.is_none());
        assert_eq!(
            detail_without_remote_sessions(&db, second)
                .await
                .unwrap()
                .customer
                .id,
            brightfield
        );
        assert!(matches!(
            move_to_customer(
                &db,
                &Clock::system(),
                first,
                harbor,
                RequesterMove::Remove,
                testing::desk(&db).await,
                &CustomerAccess::All
            )
            .await,
            Err(Error::Rule(_))
        ));
    }

    /// A ticket of `customer` opened by hand, linking no asset.
    fn by_hand(
        customer: Uuid,
        title: &str,
        requester_email: Option<&str>,
        note: Option<&str>,
    ) -> NewTicket {
        NewTicket {
            customer_id: customer,
            title: title.to_owned(),
            requester_email: requester_email.map(str::to_owned),
            note: note.map(str::to_owned),
            asset_ids: vec![],
            topic_id: None,
            priority: None,
        }
    }

    #[sqlx::test]
    async fn an_agent_opens_a_ticket_by_hand(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        testing::requester(&db, harbor, "ivo@harbor.test").await;

        let called = by_hand(
            brightfield,
            "Phone: VPN down",
            Some("Ada@Brightfield.test"),
            Some("Called at 9."),
        );
        let n = open(&db, &Clock::system(), &called, a, &CustomerAccess::All)
            .await
            .unwrap();
        let ticket = detail_without_remote_sessions(&db, n).await.unwrap();
        assert_eq!(
            ticket.requester.map(|r| r.email).as_deref(),
            Some("ada@brightfield.test")
        );
        assert!(
            matches!(&ticket.timeline[..], [TimelineEntry::Note(note)] if note.body == "Called at 9.")
        );
        assert!(!ticket.customer.is_help_desk);

        let certificate = by_hand(brightfield, "Renew the certificate", None, None);
        let planned = open(&db, &Clock::system(), &certificate, a, &CustomerAccess::All)
            .await
            .unwrap();
        assert!(
            detail_without_remote_sessions(&db, planned)
                .await
                .unwrap()
                .requester
                .is_none()
        );
        let ivo = by_hand(brightfield, "x", Some("ivo@harbor.test"), None);
        assert!(matches!(
            open(&db, &Clock::system(), &ivo, a, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
        let untitled = by_hand(brightfield, "  ", None, None);
        assert!(matches!(
            open(&db, &Clock::system(), &untitled, a, &CustomerAccess::All).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn no_ticket_is_opened_by_hand_for_a_departed_requester(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
        crate::requesters::depart(&db, ada).await.unwrap();

        let for_brightfield = by_hand(
            brightfield,
            "Phone: VPN down",
            Some("ada@brightfield.test"),
            None,
        );
        let Err(Error::Rule(why)) = open(
            &db,
            &Clock::system(),
            &for_brightfield,
            a,
            &CustomerAccess::All,
        )
        .await
        else {
            panic!("a ticket opened for a departed requester");
        };
        assert!(why.contains("departed"), "{why}");

        let for_harbor = by_hand(
            harbor,
            "Phone: VPN down",
            Some("ada@brightfield.test"),
            None,
        );
        let n = open(&db, &Clock::system(), &for_harbor, a, &CustomerAccess::All)
            .await
            .unwrap();
        let requester = detail_without_remote_sessions(&db, n)
            .await
            .unwrap()
            .requester
            .unwrap();
        assert_ne!(requester.id, ada, "the address passed to a new requester");
    }

    /// A ticket opened by hand while its customer is being offboarded waits for the offboarding,
    /// and is then refused: it does not slip in on what the customer was before.
    #[sqlx::test]
    async fn a_ticket_opened_by_hand_waits_for_its_customer_being_offboarded(db: PgPool) {
        let brightfield = testing::customer(&db, "Brightfield").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let mut offboarding = db.begin().await.unwrap();
        crate::customers::lock_active(&mut offboarding, brightfield)
            .await
            .unwrap();
        sqlx::query("UPDATE customers SET offboarded_at = now() WHERE id = $1")
            .bind(brightfield)
            .execute(&mut *offboarding)
            .await
            .unwrap();

        let other = db.clone();
        let opening = tokio::spawn(async move {
            let call = by_hand(brightfield, "Phone: VPN down", None, None);
            open(&other, &Clock::system(), &call, a, &CustomerAccess::All).await
        });
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        assert!(!opening.is_finished());
        offboarding.commit().await.unwrap();
        let Err(Error::Rule(why)) = opening.await.unwrap() else {
            panic!("a ticket opened for a customer offboarded meanwhile");
        };
        assert!(why.contains("offboarded"), "{why}");
    }

    #[sqlx::test]
    async fn an_empty_note_is_refused(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "first@brightfield.test").await;
        assert!(matches!(
            add_note(&db, &Clock::system(), n, a, "   ").await,
            Err(Error::Rule(_))
        ));
    }

    /// A key requester unmarked after the recipients were read, by code that does not hold their
    /// lock, is refused as a change to reload, not as a failure of the help desk.
    #[sqlx::test]
    async fn a_recipient_who_stopped_being_key_is_a_conflict(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let lena = testing::requester(&db, c, "lena@brightfield.test").await;
        crate::key_requesters::mark(&db, lena, None).await.unwrap();
        let a = testing::agent(&db, "marco@northgate.test").await;
        let n = testing::ticket(&db, c, None, "n1@brightfield.test").await;

        let mut tx = db.begin().await.unwrap();
        let (ticket, _) = lock(&mut tx, n).await.unwrap();
        let outgoing = Outgoing::on(
            &mut tx,
            ticket,
            a,
            "We are on it.",
            OffsetDateTime::now_utc(),
        )
        .await
        .unwrap();
        crate::key_requesters::unmark(&db, lena).await.unwrap();
        let Err(Error::Rule(why)) = outgoing
            .queue(&mut tx, &sender(), "lena@brightfield.test")
            .await
        else {
            panic!("queued to someone who is no longer a key requester");
        };
        assert!(why.contains("reload"), "{why}");
    }

    /// The database sends a message on a ticket only to its requester or to a key requester of its
    /// customer, at their contact address, also when the code is bypassed; a ticket with neither
    /// gets none.
    #[sqlx::test]
    async fn the_database_writes_only_to_the_requester_or_key_requesters(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        let lena = testing::requester(&db, c, "lena@brightfield.test").await;
        crate::requesters::add_address(&db, lena, "lena@home.test", &CustomerAccess::All)
            .await
            .unwrap();
        crate::key_requesters::mark(&db, lena, Some("lena@home.test"))
            .await
            .unwrap();
        let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
        crate::key_requesters::mark(&db, ivo, None).await.unwrap();
        let a = testing::agent(&db, "marco@northgate.test").await;
        let hers = testing::ticket(&db, c, Some(ada), "a1@brightfield.test").await;
        let none = testing::ticket(&db, c, None, "n1@brightfield.test").await;
        let send = |number: i64, to: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query(
                    "INSERT INTO messages (id, ticket_id, direction, from_address, to_address,
                                           author_id, subject, body_text)
                     SELECT $1, id, 'outbound', 'helpdesk@helpdesk.test', $3, $4, 'Re: x', 'Hi.'
                     FROM tickets WHERE number = $2",
                )
                .bind(Uuid::new_v4())
                .bind(number)
                .bind(to)
                .bind(a)
                .execute(&db)
                .await
                .is_ok()
            }
        };

        assert!(send(hers, "ada@brightfield.test").await);
        assert!(send(hers, "lena@home.test").await, "a key requester");
        assert!(send(none, "lena@home.test").await);
        assert!(
            !send(none, "lena@brightfield.test").await,
            "not the contact address"
        );
        assert!(
            !send(none, "ivo@harbor.test").await,
            "another customer's key requester"
        );
        assert!(
            !send(none, "someone@elsewhere.test").await,
            "an address of nobody"
        );
    }

    /// The names of the sites the ticket is at, in order.
    async fn at(db: &PgPool, number: i64) -> Vec<String> {
        let ticket = detail_without_remote_sessions(db, number).await.unwrap().id;
        sites(db, &[ticket])
            .await
            .unwrap()
            .remove(&ticket)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.name)
            .collect()
    }

    /// A site of the customer, by name.
    async fn site(db: &PgPool, customer: Uuid, name: &str) -> Uuid {
        crate::sites::create(db, customer, name, "Via dei Tigli 1")
            .await
            .unwrap()
    }

    /// Puts the requester at `site`, or at none.
    async fn put_at(db: &PgPool, requester: Uuid, site: Option<Uuid>) {
        let details = crate::requesters::RequesterDetails {
            site_id: site,
            ..Default::default()
        };
        crate::requesters::update(db, requester, &details)
            .await
            .unwrap();
    }

    /// A ticket that links assets is at the sites where they are: a laptop at its holder's site,
    /// a printer at its own, whatever its holder; its requester's site does not count.
    #[sqlx::test]
    async fn a_ticket_is_at_the_sites_of_its_assets(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let warehouse = site(&db, c, "Warehouse").await;
        let depot = site(&db, c, "Depot").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(lab)).await;
        let lena = testing::requester(&db, c, "lena@brightfield.test").await;
        put_at(&db, lena, Some(head)).await;
        let laptop = crate::asset_kinds::create(&db, "Laptop", true, AssetKindIcon::Generic)
            .await
            .unwrap();
        let printer = crate::asset_kinds::create(&db, "Printer", false, AssetKindIcon::Generic)
            .await
            .unwrap();
        let pc = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(laptop, "PC-0042", None, Some(depot), Some(ada)),
        )
        .await
        .unwrap();
        let printer_2f = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(printer, "Printer 2F", None, Some(warehouse), Some(ada)),
        )
        .await
        .unwrap();
        let n = testing::ticket(&db, c, Some(lena), "a1@brightfield.test").await;
        for asset in [printer_2f, pc] {
            crate::catalog::link_asset(&db, n, asset, true)
                .await
                .unwrap();
        }

        assert_eq!(at(&db, n).await, ["Lab", "Warehouse"]);
    }

    /// A ticket that links no asset is at its requester's site; without a requester it is at none,
    /// and so is one whose assets are at no site, whatever its requester.
    #[sqlx::test]
    async fn a_ticket_without_assets_is_at_its_requester_s_site(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lena = testing::requester(&db, c, "lena@brightfield.test").await;
        put_at(&db, lena, Some(head)).await;
        let hers = testing::ticket(&db, c, Some(lena), "a1@brightfield.test").await;
        let nobody = testing::ticket(&db, c, None, "a2@brightfield.test").await;
        let with_asset = testing::ticket(&db, c, Some(lena), "a3@brightfield.test").await;
        let pc = testing::asset(&db, c, "Laptop", "PC-0042").await;
        crate::catalog::link_asset(&db, with_asset, pc, true)
            .await
            .unwrap();

        assert_eq!(at(&db, hers).await, ["Head office"]);
        assert_eq!(at(&db, nobody).await, Vec::<String>::new());
        assert_eq!(
            at(&db, with_asset).await,
            Vec::<String>::new(),
            "its asset is at no site"
        );
    }

    /// A closed ticket stays at the sites it was at when it was closed, whatever happens to its
    /// assets and its requester afterwards, while one still open follows them.
    #[sqlx::test]
    async fn a_closed_ticket_keeps_its_sites(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let laptop = crate::asset_kinds::create(&db, "Laptop", true, AssetKindIcon::Generic)
            .await
            .unwrap();
        let pc = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(laptop, "PC-0042", None, None, Some(ada)),
        )
        .await
        .unwrap();
        let by_asset = testing::ticket(&db, c, None, "a1@brightfield.test").await;
        crate::catalog::link_asset(&db, by_asset, pc, true)
            .await
            .unwrap();
        let by_requester = testing::ticket(&db, c, Some(ada), "a2@brightfield.test").await;
        let open = testing::ticket(&db, c, Some(ada), "a3@brightfield.test").await;
        let resolved = testing::ticket(&db, c, Some(ada), "a4@brightfield.test").await;
        testing::set_state(&db, resolved, TicketState::Resolved)
            .await
            .unwrap();
        for n in [by_asset, by_requester] {
            testing::set_state(&db, n, TicketState::Closed)
                .await
                .unwrap();
        }

        put_at(&db, ada, Some(lab)).await;
        assert_eq!(at(&db, open).await, ["Lab"], "an open ticket follows");
        assert_eq!(at(&db, resolved).await, ["Lab"], "so does a resolved one");
        crate::catalog::update_asset(
            &db,
            pc,
            &testing::asset_details(laptop, "PC-0042", None, Some(lab), None),
        )
        .await
        .unwrap();
        crate::sites::retire(&db, head).await.unwrap();
        for n in [by_asset, by_requester] {
            assert_eq!(at(&db, n).await, ["Head office"], "ticket {n}");
        }
    }

    /// The database keeps the sites of a closed ticket also when the code is bypassed: closing it
    /// keeps them, closing it again changes nothing, and one that stops being closed follows the
    /// rule again.
    #[sqlx::test]
    async fn the_database_keeps_the_sites_of_closed_tickets(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let n = testing::ticket(&db, c, Some(ada), "a1@brightfield.test").await;
        testing::let_tickets_change_past_the_core(&db).await;
        let set_state_raw = |state: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query("UPDATE tickets SET state = $2 WHERE number = $1")
                    .bind(n)
                    .bind(state)
                    .execute(&db)
                    .await
                    .unwrap();
            }
        };

        set_state_raw("closed").await;
        put_at(&db, ada, Some(lab)).await;
        assert_eq!(at(&db, n).await, ["Head office"]);
        set_state_raw("closed").await;
        assert_eq!(at(&db, n).await, ["Head office"], "closed again");
        set_state_raw("open").await;
        assert_eq!(at(&db, n).await, ["Lab"], "no longer closed");
        put_at(&db, ada, None).await;
        set_state_raw("closed").await;
        put_at(&db, ada, Some(lab)).await;
        assert_eq!(at(&db, n).await, Vec::<String>::new(), "closed at no site");
    }

    /// A requester identified with the wrong customer moves with all their tickets, closed ones
    /// included. The sites a closed ticket was kept at are its old customer's, so they go, as its
    /// assets do: it is at no site. The others follow the rule, and the requester leaves their site.
    #[sqlx::test]
    async fn a_closed_ticket_moved_with_its_requester_leaves_its_sites(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let printer = testing::asset_kind(&db, "Printer").await;
        let printer_2f = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(printer, "Printer 2F", None, Some(lab), None),
        )
        .await
        .unwrap();
        let by_requester = testing::ticket(&db, c, Some(ada), "a1@brightfield.test").await;
        let by_asset = testing::ticket(&db, c, Some(ada), "a2@brightfield.test").await;
        crate::catalog::link_asset(&db, by_asset, printer_2f, true)
            .await
            .unwrap();
        for n in [by_requester, by_asset] {
            testing::set_state(&db, n, TicketState::Closed)
                .await
                .unwrap();
        }
        let open = testing::ticket(&db, c, Some(ada), "a3@brightfield.test").await;

        crate::requesters::move_to_customer(
            &db,
            &Clock::system(),
            ada,
            harbor,
            testing::desk(&db).await,
            &CustomerAccess::All,
        )
        .await
        .unwrap();
        for n in [by_requester, by_asset, open] {
            assert_eq!(at(&db, n).await, Vec::<String>::new(), "ticket {n}");
        }
    }

    /// The database keeps the sites a ticket was closed at only for a closed ticket, and only sites
    /// of its own customer, also when the code is bypassed: a ticket moved to another customer
    /// leaves them.
    #[sqlx::test]
    async fn the_database_keeps_only_sites_of_the_customer_of_a_closed_ticket(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let quay = site(&db, harbor, "Quay office").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let closed = testing::ticket(&db, c, Some(ada), "a1@brightfield.test").await;
        testing::set_state(&db, closed, TicketState::Closed)
            .await
            .unwrap();
        let open = testing::ticket(&db, c, Some(ada), "a2@brightfield.test").await;
        let keep = |number: i64, customer: Uuid, site: Uuid| {
            let db = db.clone();
            async move {
                sqlx::query(
                    "INSERT INTO closed_ticket_sites (ticket_id, customer_id, site_id)
                     SELECT id, $2, $3 FROM tickets WHERE number = $1",
                )
                .bind(number)
                .bind(customer)
                .bind(site)
                .execute(&db)
                .await
            }
        };

        assert!(keep(open, c, lab).await.is_err(), "a ticket not closed");
        assert!(
            keep(closed, harbor, quay).await.is_err(),
            "a site of another customer than the ticket's"
        );
        assert!(
            keep(closed, c, quay).await.is_err(),
            "a site of another customer"
        );
        assert_eq!(at(&db, closed).await, ["Head office"]);

        testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query("UPDATE tickets SET customer_id = $2, requester_id = NULL WHERE number = $1")
            .bind(closed)
            .bind(harbor)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(at(&db, closed).await, Vec::<String>::new(), "moved");
    }

    /// A requester moved while one of their tickets is being closed waits for the close, then
    /// takes the ticket along without the sites it was just closed at.
    #[sqlx::test]
    async fn a_requester_moved_while_their_ticket_closes_takes_it_without_its_sites(db: PgPool) {
        tokio::time::timeout(std::time::Duration::from_secs(30), moved_while_closing(db))
            .await
            .expect("the statements did not end in time");
    }

    async fn moved_while_closing(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let head = site(&db, c, "Head office").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let n = testing::ticket(&db, c, Some(ada), "a1@brightfield.test").await;

        testing::let_tickets_change_past_the_core(&db).await;
        let mut closing = db.begin().await.unwrap();
        sqlx::query("UPDATE tickets SET state = 'closed' WHERE number = $1")
            .bind(n)
            .execute(&mut *closing)
            .await
            .unwrap();
        let other = db.clone();
        let moving = tokio::spawn(async move {
            crate::requesters::move_to_customer(
                &other,
                &Clock::system(),
                ada,
                harbor,
                testing::desk(&other).await,
                &CustomerAccess::All,
            )
            .await
        });
        assert!(
            testing::some_statement_waits_for_a_lock(&db).await,
            "the move did not wait for the close"
        );
        assert!(!moving.is_finished(), "the move ended before the close");
        closing.commit().await.unwrap();
        moving.await.unwrap().unwrap();
        assert_eq!(state(&db, n).await, "closed");
        assert_eq!(at(&db, n).await, Vec::<String>::new());
    }

    /// Closing a ticket reads where its assets are without waiting for a change being made to them,
    /// which locks them before any ticket: the ticket is closed where they were before that change.
    #[sqlx::test]
    async fn closing_does_not_wait_for_an_asset_being_moved(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let printer = testing::asset_kind(&db, "Printer").await;
        let printer_2f = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(printer, "Printer 2F", None, Some(head), None),
        )
        .await
        .unwrap();
        let n = testing::ticket(&db, c, None, "a1@brightfield.test").await;
        crate::catalog::link_asset(&db, n, printer_2f, true)
            .await
            .unwrap();

        let mut moving = db.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM assets WHERE id = $1 FOR NO KEY UPDATE")
            .bind(printer_2f)
            .execute(&mut *moving)
            .await
            .unwrap();
        sqlx::query("UPDATE assets SET site_id = $2 WHERE id = $1")
            .bind(printer_2f)
            .bind(lab)
            .execute(&mut *moving)
            .await
            .unwrap();
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            testing::set_state(&db, n, TicketState::Closed),
        )
        .await
        .expect("closing waited for the asset")
        .unwrap();
        moving.commit().await.unwrap();
        assert_eq!(at(&db, n).await, ["Head office"]);
    }

    /// The tickets already closed when the sites of tickets came in stay at the sites they were at
    /// then, by their assets or their requester.
    #[sqlx::test(migrations = false)]
    async fn tickets_closed_before_keep_the_sites_they_had(db: PgPool) {
        let migrator = sqlx::migrate!();
        let this = migrator
            .iter()
            .find(|m| &*m.description == "ticket sites")
            .unwrap()
            .version;
        migrator.run_to(this - 1, &db).await.unwrap();
        let c = testing::customer(&db, "Brightfield").await;
        let head = site(&db, c, "Head office").await;
        let lab = site(&db, c, "Lab").await;
        let ada = testing::requester(&db, c, "ada@brightfield.test").await;
        put_at(&db, ada, Some(head)).await;
        let printer = testing::asset_kind(&db, "Printer").await;
        let printer_2f = crate::catalog::create_asset(
            &db,
            c,
            &testing::asset_details(printer, "Printer 2F", None, Some(lab), None),
        )
        .await
        .unwrap();
        // Written directly: the code of today writes columns this schema does not have yet.
        let by_asset =
            testing::ticket_without_origin(&db, c, Some(ada), "a1@brightfield.test").await;
        sqlx::query(
            "INSERT INTO ticket_assets (ticket_id, customer_id, asset_id)
             SELECT id, customer_id, $2 FROM tickets WHERE number = $1",
        )
        .bind(by_asset)
        .bind(printer_2f)
        .execute(&db)
        .await
        .unwrap();
        let by_requester =
            testing::ticket_without_origin(&db, c, Some(ada), "a2@brightfield.test").await;
        let open = testing::ticket_without_origin(&db, c, Some(ada), "a3@brightfield.test").await;
        sqlx::query("UPDATE tickets SET state = 'closed' WHERE number = ANY($1)")
            .bind([by_asset, by_requester])
            .execute(&db)
            .await
            .unwrap();

        migrator.run(&db).await.unwrap();
        put_at(&db, ada, Some(lab)).await;
        crate::catalog::update_asset(
            &db,
            printer_2f,
            &testing::asset_details(printer, "Printer 2F", None, Some(head), None),
        )
        .await
        .unwrap();
        assert_eq!(at(&db, by_asset).await, ["Lab"]);
        assert_eq!(at(&db, by_requester).await, ["Head office"]);
        assert_eq!(at(&db, open).await, ["Lab"]);
    }

    #[test]
    fn reply_subjects_do_not_stack() {
        assert_eq!(
            reply_subject("PC will not start", 7),
            "Re: PC will not start [#7]"
        );
        assert_eq!(
            reply_subject("Re: PC will not start", 7),
            "Re: PC will not start [#7]"
        );
    }

    /// Bo, limited to `customers` and assigned the tickets `assigned`, and a transaction that has
    /// begun narrowing his customer access to none, locking him as `agents::set_customer_access`
    /// does.
    async fn narrowing_bo(
        db: &PgPool,
        customers: &[Uuid],
        assigned: &[i64],
    ) -> (Uuid, sqlx::Transaction<'static, Postgres>) {
        let bo: Uuid = sqlx::query_scalar(
            "INSERT INTO agents (id, email, name, password_hash, role_id, all_customers)
             VALUES (gen_random_uuid(), 'bo@northgate.test', 'Bo', 'x',
                     (SELECT id FROM roles WHERE is_default), false)
             RETURNING id",
        )
        .fetch_one(db)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO agent_customers (agent_id, customer_id) SELECT $1, unnest($2::uuid[])",
        )
        .bind(bo)
        .bind(customers)
        .execute(db)
        .await
        .unwrap();
        for &number in assigned {
            testing::assign(db, number, Some(bo)).await.unwrap();
        }
        let mut narrowing = db.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM agents WHERE id = $1 FOR UPDATE")
            .bind(bo)
            .execute(&mut *narrowing)
            .await
            .unwrap();
        sqlx::query("DELETE FROM agent_customers WHERE agent_id = $1")
            .bind(bo)
            .execute(&mut *narrowing)
            .await
            .unwrap();
        (bo, narrowing)
    }

    /// Assigning a ticket to an agent whose customer access is being narrowed waits for it, and is
    /// then refused, so that no ticket is left assigned to an agent without access to its customer.
    #[sqlx::test]
    async fn assigning_waits_for_a_narrowing_of_the_assignee_under_way(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let n = testing::ticket(&db, c, None, "<a1@brightfield.test>").await;
        let (bo, narrowing) = narrowing_bo(&db, &[c], &[]).await;
        let assigning = tokio::spawn({
            let db = db.clone();
            async move { testing::assign(&db, n, Some(bo)).await }
        });
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        narrowing.commit().await.unwrap();
        let assigned = assigning.await.unwrap();
        assert!(matches!(assigned, Err(Error::Rule(_))), "{assigned:?}");
    }

    /// Moving a ticket to a customer its assignee is losing access to waits for the narrowing
    /// under way, and then unassigns it.
    #[sqlx::test]
    async fn moving_waits_for_a_narrowing_of_the_assignee_under_way(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let harbor = testing::customer(&db, "Harbor Lane").await;
        let n = testing::ticket(&db, c, None, "<a1@brightfield.test>").await;
        let (_, narrowing) = narrowing_bo(&db, &[c, harbor], &[n]).await;
        let moving = tokio::spawn({
            let db = db.clone();
            async move {
                move_to_customer(
                    &db,
                    &Clock::system(),
                    n,
                    harbor,
                    RequesterMove::Remove,
                    testing::desk(&db).await,
                    &CustomerAccess::All,
                )
                .await
            }
        });
        assert!(testing::some_statement_waits_for_a_lock(&db).await);
        narrowing.commit().await.unwrap();
        moving.await.unwrap().unwrap();
        let assignee: Option<Uuid> =
            sqlx::query_scalar("SELECT assignee_id FROM tickets WHERE number = $1")
                .bind(n)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(assignee, None);
    }

    /// The database keeps the rules of a ticket's topic also when the code is bypassed: a retired
    /// topic is given to no ticket, opened or changed, while one that has it keeps it, also when it
    /// is written again or the ticket changes otherwise; and a closed ticket's topic changes no
    /// more.
    #[sqlx::test]
    async fn the_database_keeps_the_rules_of_a_tickets_topic(db: PgPool) {
        let c = testing::customer(&db, "Brightfield").await;
        let topic = |en: &'static str, it: &'static str| {
            let db = db.clone();
            async move {
                let names = [("en", en), ("it", it)]
                    .into_iter()
                    .map(|(l, n)| (l.to_owned(), n.to_owned()))
                    .collect();
                crate::topics::create(&db, None, &names).await.unwrap()
            }
        };
        let mail = topic("Mail", "Posta").await;
        let fax = topic("Fax", "Fax").await;
        let holding = testing::ticket(&db, c, None, "h1@brightfield.test").await;
        let other = testing::ticket(&db, c, None, "o1@brightfield.test").await;
        let set = |number: i64, topic: Option<Uuid>| {
            let db = db.clone();
            async move {
                sqlx::query("UPDATE tickets SET topic_id = $2 WHERE number = $1")
                    .bind(number)
                    .bind(topic)
                    .execute(&db)
                    .await
                    .map(|_| ())
            }
        };
        let refused = |result: std::result::Result<(), sqlx::Error>| {
            result
                .expect_err("refused")
                .as_database_error()
                .and_then(|e| e.constraint().map(str::to_owned))
        };
        set(holding, Some(fax)).await.unwrap();
        sqlx::query("UPDATE topics SET retired_at = now() WHERE id = $1")
            .bind(fax)
            .execute(&db)
            .await
            .unwrap();

        assert_eq!(
            refused(set(other, Some(fax)).await).as_deref(),
            Some("tickets_topic_not_retired"),
            "a retired topic as a new value"
        );
        let opened = sqlx::query(
            "INSERT INTO tickets (id, origin, customer_id, title, topic_id)
             VALUES ($1, 'agent', $2, 'Fax down', $3)",
        )
        .bind(Uuid::new_v4())
        .bind(c)
        .bind(fax)
        .execute(&db)
        .await
        .map(|_| ());
        assert_eq!(
            refused(opened).as_deref(),
            Some("tickets_topic_not_retired"),
            "a ticket opened with a retired topic"
        );
        set(holding, Some(fax)).await.expect("its own topic again");
        testing::let_tickets_change_past_the_core(&db).await;
        sqlx::query("UPDATE tickets SET priority = 'high' WHERE number = $1")
            .bind(holding)
            .execute(&db)
            .await
            .expect("another change of a ticket with a retired topic");

        testing::set_state(&db, holding, TicketState::Closed)
            .await
            .unwrap();
        for topic in [Some(mail), None] {
            assert_eq!(
                refused(set(holding, topic).await).as_deref(),
                Some("tickets_topic_not_closed"),
                "{topic:?} on a closed ticket"
            );
        }
        set(holding, Some(fax))
            .await
            .expect("a closed ticket's own topic again");
    }
}
