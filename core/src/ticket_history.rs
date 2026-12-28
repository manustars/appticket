//! The history of each ticket (docs/domain-rules.md, "Tickets"): every change of its state, its
//! waiting reason, its priority and its customer, with its instant and who or what made it. The
//! core's own record, apart from the events told to add-ons.

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::{Date, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result};
use crate::tickets::{Party, Priority, TicketState, message_shown};
use crate::waiting::{NewState, Waiting, WaitingReason, agreed_date_as_written};

/// Who or what changes a ticket.
#[derive(Debug, Clone, Copy)]
pub enum Changer {
    /// An agent.
    Agent(Uuid),
    /// A received message that joined the ticket.
    Message(Uuid),
    /// An add-on, resolving a ticket it opened.
    Addon(Uuid),
    /// The product itself, returning to Open a ticket that waited for an agreed date
    /// (`agreed_dates`).
    Product,
}

/// What a ticket changes to.
#[derive(Debug, Clone, Copy)]
pub(crate) enum NewValue {
    /// A state, with its waiting reason: on a ticket that waits already, the reason it changes to.
    State(NewState),
    Priority(Priority),
    /// The customer it moves to.
    Customer(Uuid),
}

/// The SQL expression for the last instant on the ticket `t`: of its opening, its turn, its last
/// change and the last message or note on it, an announcement sent from it included, and, as a child
/// lists them, of the last announcement of its parent. Expands to a literal, to put into `concat!`;
/// an index gives each of them.
macro_rules! last_instant {
    () => {
        "greatest(t.created_at, t.turn_since,
                  (SELECT h.changed_at FROM ticket_history h WHERE h.ticket_id = t.id
                   ORDER BY h.id DESC LIMIT 1),
                  (SELECT max(m.created_at) FROM messages m WHERE m.ticket_id = t.id),
                  (SELECT max(n.created_at) FROM notes n WHERE n.ticket_id = t.id),
                  (SELECT max(p.created_at) FROM announcements p WHERE p.ticket_id = t.parent_id))"
    };
}

/// The one instant of all that a transaction writes on the ticket and changes of it, by which its
/// instants never go back: the core's clock, or, where the clock of another replica or, before
/// the upgrade, of the database was ahead, just after the last one on the ticket, so that what is
/// written now also comes after it wherever it is read by time. Locks the ticket, if the caller has
/// not yet, for it to hold.
pub(crate) async fn instant_on(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    clock: &Clock,
) -> sqlx::Result<OffsetDateTime> {
    // Apart from the reading, which would not see what was written while it waited for the lock.
    sqlx::query("SELECT 1 FROM tickets WHERE id = $1 FOR UPDATE")
        .bind(ticket)
        .execute(&mut **tx)
        .await?;
    sqlx::query_scalar(concat!(
        "SELECT greatest($2, ",
        last_instant!(),
        " + interval '1 microsecond') FROM tickets t WHERE t.id = $1"
    ))
    .bind(ticket)
    .bind(clock.now())
    .fetch_one(&mut **tx)
    .await
}

/// Writes in the history that `by` changes each of `tickets` to `to`, but those that are so
/// already: before the change itself, as what a ticket changes from is read here. The tickets are
/// locked by the caller, and so is the agent who makes the change, before them (`advisory_locks`,
/// "The order of locks"). `at` is the instant of the change: [`instant_on`] the ticket, or, for
/// several, the core's clock, which each takes its last instant in place of where that is later.
/// Returns the tickets that change, each with the instant of its change.
///
/// The database refuses a change of a ticket's state, waiting reason, priority or customer that is
/// not here (migrations 0076 and 0078).
pub(crate) async fn record(
    tx: &mut Transaction<'_, Postgres>,
    tickets: &[Uuid],
    to: NewValue,
    by: Changer,
    at: OffsetDateTime,
) -> sqlx::Result<Vec<(Uuid, OffsetDateTime)>> {
    let (state, priority, customer) = match to {
        NewValue::State(new) => (Some(new.state()), None, None),
        NewValue::Priority(priority) => (None, Some(priority), None),
        NewValue::Customer(customer) => (None, None, Some(customer)),
    };
    let waiting = match to {
        NewValue::State(new) => new.waiting(),
        NewValue::Priority(_) | NewValue::Customer(_) => None,
    };
    let (agent, message, addon, product) = match by {
        Changer::Agent(id) => (Some(id), None, None, false),
        Changer::Message(id) => (None, Some(id), None, false),
        Changer::Addon(id) => (None, None, Some(id), false),
        Changer::Product => (None, None, None, true),
    };
    sqlx::query_as(concat!(
        "INSERT INTO ticket_history (ticket_id, changed_at, old_state, new_state,
                                     old_priority, new_priority, old_customer_id, new_customer_id,
                                     agent_id, message_id, addon_id, by_product,
                                     old_waiting_reason, old_agreed_date,
                                     new_waiting_reason, new_agreed_date)
         SELECT t.id,
                greatest($2, ",
        last_instant!(),
        "),
                CASE WHEN t.state <> $3 THEN t.state END, CASE WHEN t.state <> $3 THEN $3 END,
                CASE WHEN $4::text IS NOT NULL THEN t.priority END, $4,
                CASE WHEN $5::uuid IS NOT NULL THEN t.customer_id END, $5,
                $6, $7, $8, $11,
                -- What it waited for, when that alone changes.
                CASE WHEN t.state = $3 THEN t.waiting_reason END,
                CASE WHEN t.state = $3 THEN t.agreed_date END,
                $9, $10
         FROM tickets t
         WHERE t.id = ANY($1)
           AND (t.state <> $3 OR t.priority <> $4 OR t.customer_id <> $5
                OR (t.state = $3 AND (t.waiting_reason, t.agreed_date)
                                     IS DISTINCT FROM ($9::text, $10::date)))
         ORDER BY t.number
         RETURNING ticket_id, changed_at"
    ))
    .bind(tickets)
    .bind(at)
    .bind(state)
    .bind(priority)
    .bind(customer)
    .bind(agent)
    .bind(message)
    .bind(addon)
    .bind(waiting.map(Waiting::reason))
    .bind(waiting.and_then(Waiting::agreed_date))
    .bind(product)
    .fetch_all(&mut **tx)
    .await
}

/// A change in a ticket's history.
#[derive(Serialize, ToSchema)]
pub struct TicketChange {
    /// When it was made.
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    pub change: TicketChanged,
    pub made_by: TicketChangedBy,
}

/// What changed, from its old value to its new one, which are never the same.
#[derive(Serialize, ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TicketChanged {
    State {
        old: TicketState,
        new: TicketState,
        /// What the ticket waits for from then on, when it was put in Waiting. Null with any other
        /// state, and on a change made before the help desk ran the release that asks for a reason.
        waiting_reason: Option<WaitingReason>,
        /// The day the intervention it waits for was agreed for, as year, month and day.
        #[serde(serialize_with = "agreed_date_as_written")]
        #[schema(value_type = Option<String>, format = Date)]
        agreed_date: Option<Date>,
    },
    /// A waiting ticket went on waiting for another reason, or for an intervention agreed for
    /// another day.
    WaitingReason {
        old: WaitedFor,
        new: WaitedFor,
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

/// What a ticket waited for.
#[derive(Serialize, ToSchema)]
pub struct WaitedFor {
    pub reason: WaitingReason,
    /// The day the intervention was agreed for, as year, month and day; null with any other reason.
    #[serde(serialize_with = "agreed_date_as_written")]
    #[schema(value_type = Option<String>, format = Date)]
    pub agreed_date: Option<Date>,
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
pub enum TicketChangedBy {
    /// An agent: by hand, with a reply, by attaching an inbox message to the ticket, by accepting a
    /// proposal, by moving its requester, or by resolving the children of a parent ticket.
    Agent { agent: Party },
    /// A received message that reopened the ticket, one of those on it: null when the ticket does
    /// not show it to the agent, as a parent ticket does not a message of another customer's.
    Message { message_id: Option<Uuid> },
    /// An add-on that resolved a ticket it opened, by its name and the display name it gave, if
    /// any, which agents read in place of it.
    Addon {
        addon: String,
        display_name: Option<String>,
    },
    /// The product itself: the ticket waited for an intervention agreed for a date, and returned to
    /// Open by itself on that day.
    Product,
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
        changed_at: OffsetDateTime,
        old_state: Option<TicketState>,
        new_state: Option<TicketState>,
        old_waiting_reason: Option<WaitingReason>,
        old_agreed_date: Option<Date>,
        new_waiting_reason: Option<WaitingReason>,
        new_agreed_date: Option<Date>,
        old_priority: Option<Priority>,
        new_priority: Option<Priority>,
        old_customer_id: Option<Uuid>,
        old_customer_name: Option<String>,
        new_customer_id: Option<Uuid>,
        new_customer_name: Option<String>,
        agent_id: Option<Uuid>,
        agent_name: Option<String>,
        by_message: bool,
        by_product: bool,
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
    let is_parent = crate::parents::is_parent(db, number).await?;
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT h.changed_at, h.old_state, h.new_state, h.old_priority, h.new_priority,
                h.old_waiting_reason, h.old_agreed_date, h.new_waiting_reason, h.new_agreed_date,
                o.id AS old_customer_id, o.name AS old_customer_name,
                n.id AS new_customer_id, n.name AS new_customer_name,
                h.agent_id, a.name AS agent_name, h.message_id IS NOT NULL AS by_message,
                h.by_product,
                CASE WHEN ",
        message_shown!("$2", "$3"),
        " THEN m.id END AS message_id,
                d.name AS addon, d.display_name AS addon_display_name
         FROM ticket_history h
         LEFT JOIN customers o ON o.id = h.old_customer_id
                              AND ($2::uuid[] IS NULL OR o.id = ANY($2))
         LEFT JOIN customers n ON n.id = h.new_customer_id
                              AND ($2::uuid[] IS NULL OR n.id = ANY($2))
         LEFT JOIN agents a ON a.id = h.agent_id
         LEFT JOIN messages m ON m.id = h.message_id
         LEFT JOIN addons d ON d.id = h.addon_id
         WHERE h.ticket_id = $1
         ORDER BY h.id DESC",
    ))
    .bind(ticket)
    .bind(access.narrowing())
    .bind(is_parent)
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
                row.old_waiting_reason.zip(row.new_waiting_reason),
                row.old_priority.zip(row.new_priority),
            ) {
                (Some((old, new)), _, _) => TicketChanged::State {
                    old,
                    new,
                    waiting_reason: row.new_waiting_reason,
                    agreed_date: row.new_agreed_date,
                },
                (None, Some((old, new)), _) => TicketChanged::WaitingReason {
                    old: WaitedFor {
                        reason: old,
                        agreed_date: row.old_agreed_date,
                    },
                    new: WaitedFor {
                        reason: new,
                        agreed_date: row.new_agreed_date,
                    },
                },
                (None, None, Some((old, new))) => TicketChanged::Priority { old, new },
                (None, None, None) => TicketChanged::Customer {
                    old: customer(row.old_customer_id, row.old_customer_name),
                    new: customer(row.new_customer_id, row.new_customer_name),
                },
            };
            let made_by = if let Some((id, name)) = row.agent_id.zip(row.agent_name) {
                TicketChangedBy::Agent {
                    agent: Party { id, name },
                }
            } else if row.by_message {
                TicketChangedBy::Message {
                    message_id: row.message_id,
                }
            } else if row.by_product {
                TicketChangedBy::Product
            } else {
                TicketChangedBy::Addon {
                    addon: row.addon.unwrap_or_default(),
                    display_name: row.addon_display_name,
                }
            };
            TicketChange {
                at: row.changed_at,
                change,
                made_by,
            }
        })
        .collect())
}
