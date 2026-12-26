//! The history of each ticket (docs/domain-rules.md, "Tickets"): every change of its state, its
//! priority and its customer, with its instant and who or what made it. The core's own record,
//! apart from the events told to add-ons.

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result};
use crate::tickets::{Party, Priority, TicketState};

/// Who or what changes a ticket.
#[derive(Debug, Clone, Copy)]
pub enum Changer {
    /// An agent.
    Agent(Uuid),
    /// A received message that joined the ticket.
    Message(Uuid),
    /// An add-on, resolving a ticket it opened.
    Addon(Uuid),
}

/// What a ticket changes to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum To {
    State(TicketState),
    Priority(Priority),
    /// The customer it moves to.
    Customer(Uuid),
}

/// Writes in the history that `by` changes each of `tickets` to `to`, but those that are so
/// already: before the change itself, as what a ticket changes from is read here. The tickets are
/// locked by the caller, and so is the agent who makes the change, before them (`advisory_locks`,
/// "The order of locks"). Returns the instant of the change, the last one of several tickets':
/// `at`, taken from the core's clock once the tickets are locked, or, where the clock of another
/// replica was ahead, that of what happened last on the ticket, so that a ticket's instants never
/// go back.
///
/// The database refuses to save a change of a ticket's state, priority or customer that is not
/// here (migration 0076).
pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    tickets: &[Uuid],
    to: To,
    by: Changer,
    at: OffsetDateTime,
) -> sqlx::Result<OffsetDateTime> {
    let (state, priority, customer) = match to {
        To::State(state) => (Some(state), None, None),
        To::Priority(priority) => (None, Some(priority), None),
        To::Customer(customer) => (None, None, Some(customer)),
    };
    let (agent, message, addon) = match by {
        Changer::Agent(id) => (Some(id), None, None),
        Changer::Message(id) => (None, Some(id), None),
        Changer::Addon(id) => (None, None, Some(id)),
    };
    let instants: Vec<OffsetDateTime> = sqlx::query_scalar(
        "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state,
                                     old_priority, new_priority, old_customer_id, new_customer_id,
                                     agent_id, message_id, addon_id)
         SELECT t.id,
                greatest($2, t.created_at, t.turn_since,
                         (SELECT h.changed_at FROM ticket_history h WHERE h.ticket_id = t.id
                          ORDER BY h.id DESC LIMIT 1)),
                CASE WHEN $3::text IS NOT NULL THEN t.state END, $3,
                CASE WHEN $4::text IS NOT NULL THEN t.priority END, $4,
                CASE WHEN $5::uuid IS NOT NULL THEN t.customer_id END, $5,
                $6, $7, $8
         FROM tickets t
         WHERE t.id = ANY($1) AND (t.state <> $3 OR t.priority <> $4 OR t.customer_id <> $5)
         ORDER BY t.number
         RETURNING changed_at",
    )
    .bind(tickets)
    .bind(at)
    .bind(state)
    .bind(priority)
    .bind(customer)
    .bind(agent)
    .bind(message)
    .bind(addon)
    .fetch_all(&mut **tx)
    .await?;
    Ok(instants.into_iter().max().unwrap_or(at))
}

/// A change in a ticket's history.
#[derive(Serialize, ToSchema)]
pub struct TicketChange {
    pub id: i64,
    /// When it was made.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    pub change: Changed,
    pub made_by: MadeBy,
}

/// What changed, from its old value to its new one, which are never the same.
#[derive(Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Changed {
    State {
        old: TicketState,
        new: TicketState,
    },
    Priority {
        old: Priority,
        new: Priority,
    },
    /// The ticket moved to another customer. Either is null when it is outside the agent's
    /// customer access.
    Customer {
        old: Option<ChangedCustomer>,
        new: Option<ChangedCustomer>,
    },
}

/// A customer a ticket moved from or to, by the name it has now.
#[derive(Serialize, ToSchema)]
pub struct ChangedCustomer {
    pub id: Uuid,
    pub name: String,
}

/// Who or what made a change of a ticket, by the name they have now.
#[derive(Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MadeBy {
    /// An agent: by hand, with a reply, by attaching an inbox message to the ticket, by accepting a
    /// proposal, by moving its requester, or by resolving the children of a parent ticket.
    Agent { agent: Party },
    /// A received message that reopened the ticket, one of those on it.
    Message { message_id: Uuid },
    /// An add-on that resolved a ticket it opened, by its name and the display name it gave, if
    /// any, which agents read in place of it.
    Addon {
        addon: String,
        display_name: Option<String>,
    },
}

/// The history of the ticket numbered `number`, newest first, as an agent with `access` reads it:
/// the ticket is not found when its customer is outside it, and a customer it moved from or to that
/// is outside it is not named.
pub async fn of_ticket(
    db: &PgPool,
    number: i64,
    access: &CustomerAccess,
) -> Result<Vec<TicketChange>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        changed_at: OffsetDateTime,
        old_state: Option<TicketState>,
        new_state: Option<TicketState>,
        old_priority: Option<Priority>,
        new_priority: Option<Priority>,
        old_customer_id: Option<Uuid>,
        old_customer_name: Option<String>,
        new_customer_id: Option<Uuid>,
        new_customer_name: Option<String>,
        agent_id: Option<Uuid>,
        agent_name: Option<String>,
        message_id: Option<Uuid>,
        addon: Option<String>,
        addon_display_name: Option<String>,
    }
    let ticket: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM tickets
         WHERE number = $1 AND ($2::uuid[] IS NULL OR customer_id = ANY($2))",
    )
    .bind(number)
    .bind(access.narrowing())
    .fetch_optional(db)
    .await?;
    let ticket = ticket.ok_or(Error::NotFound("ticket"))?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT h.id, h.changed_at, h.old_state, h.new_state, h.old_priority, h.new_priority,
                o.id AS old_customer_id, o.name AS old_customer_name,
                n.id AS new_customer_id, n.name AS new_customer_name,
                h.agent_id, a.name AS agent_name, h.message_id,
                d.name AS addon, d.display_name AS addon_display_name
         FROM ticket_history h
         LEFT JOIN customers o ON o.id = h.old_customer_id
                              AND ($2::uuid[] IS NULL OR o.id = ANY($2))
         LEFT JOIN customers n ON n.id = h.new_customer_id
                              AND ($2::uuid[] IS NULL OR n.id = ANY($2))
         LEFT JOIN agents a ON a.id = h.agent_id
         LEFT JOIN addons d ON d.id = h.addon_id
         WHERE h.ticket_id = $1
         ORDER BY h.id DESC",
    )
    .bind(ticket)
    .bind(access.narrowing())
    .fetch_all(db)
    .await?;
    let customer = |id: Option<Uuid>, name: Option<String>| {
        id.zip(name).map(|(id, name)| ChangedCustomer { id, name })
    };
    Ok(rows
        .into_iter()
        .map(|row| {
            let change = match (
                row.old_state.zip(row.new_state),
                row.old_priority.zip(row.new_priority),
            ) {
                (Some((old, new)), _) => Changed::State { old, new },
                (None, Some((old, new))) => Changed::Priority { old, new },
                (None, None) => Changed::Customer {
                    old: customer(row.old_customer_id, row.old_customer_name),
                    new: customer(row.new_customer_id, row.new_customer_name),
                },
            };
            let made_by = match (row.agent_id.zip(row.agent_name), row.message_id) {
                (Some((id, name)), _) => MadeBy::Agent {
                    agent: Party { id, name },
                },
                (None, Some(message_id)) => MadeBy::Message { message_id },
                (None, None) => MadeBy::Addon {
                    addon: row.addon.unwrap_or_default(),
                    display_name: row.addon_display_name,
                },
            };
            TicketChange {
                id: row.id,
                at: row.changed_at,
                change,
                made_by,
            }
        })
        .collect())
}
