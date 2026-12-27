//! What the SLA tab tells beside the shares of deadlines met (docs/domain-rules.md, "Statistics"): the
//! open tickets with their nearest deadline, the deadlines missed one by one, and what the shares are
//! read with, the tickets whose priority changed, those reopened and the inbox messages sorted in time.

use std::cmp::Reverse;
use std::collections::HashMap;

use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tokio::task::coop::consume_budget;
use utoipa::ToSchema;
use uuid::Uuid;

use super::times::{Hours, counting_in};
use super::{Figure, Filters, Span, complete_from, whole_percent};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::migrations;
use crate::slas::written_day;
use crate::ticket_deadlines::{self, Kind, State, TicketDeadline};
use crate::tickets::Priority;
// `ticket_counts!` expands to it.
use crate::topics::topic_or_under;

/// How many tickets, and how many deadlines missed, the tab lists at most: the first ones, beside how
/// many there are in all.
const LISTED: usize = 100;

/// The tickets open now with a deadline that has not ended, whatever the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsDeadlinesNow)]
pub struct DeadlinesNow {
    /// How many there are.
    of: i64,
    /// The first 100 of them: the one whose nearest deadline is due first comes first, one past due
    /// before those to come, and those whose only deadline is stopped come last.
    tickets: Vec<OpenWithDeadline>,
}

/// A ticket open now, with the nearest of its deadlines.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOpenWithDeadline)]
pub struct OpenWithDeadline {
    number: i64,
    title: String,
    customer_name: String,
    priority: Priority,
    /// Its nearest deadline, or the solution's that is stopped when it has no other.
    deadline: TicketDeadline,
}

#[derive(sqlx::FromRow)]
pub(super) struct OpenRow {
    id: Uuid,
    number: i64,
    title: String,
    customer_name: String,
    priority: Priority,
    of: i64,
}

/// The tickets [`DeadlinesNow`] lists, in its order, in the caller's transaction.
pub(super) async fn open_with_deadlines_first(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
) -> Result<Vec<OpenRow>> {
    // In the order of `ticket_deadlines`, which says of the ones listed which deadline is the nearest.
    let query = sqlx::query_as(concat!(
        "WITH due AS (
             SELECT d.ticket_id, min(d.due_at) AS due_at
             FROM ticket_deadlines d WHERE d.ended_at IS NULL GROUP BY d.ticket_id
         )
         SELECT t.id, t.number, t.title, c.name AS customer_name, t.priority, first.of
         FROM (
             SELECT t.id, due.due_at, count(*) OVER () AS of
             FROM due JOIN tickets t ON t.id = due.ticket_id
             WHERE ",
        still_open!("t.state"),
        " AND ",
        ticket_counts!(),
        " ORDER BY due.due_at NULLS LAST, t.number LIMIT $6
         ) first JOIN tickets t ON t.id = first.id JOIN customers c ON c.id = t.customer_id
         ORDER BY first.due_at NULLS LAST, t.number"
    ));
    Ok(counting!(query, access, filters)
        .bind(i64::try_from(LISTED).unwrap_or(i64::MAX))
        .fetch_all(db)
        .await?)
}

impl DeadlinesNow {
    /// The tickets of `rows` with where their deadlines stand at `now`, as the ticket itself says it.
    /// They are read after the rows: one whose deadlines all ended in between is left out.
    pub(super) async fn of(
        db: &PgPool,
        rows: Vec<OpenRow>,
        now: OffsetDateTime,
    ) -> Result<DeadlinesNow> {
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        let mut deadlines = ticket_deadlines::of_tickets(db, &ids, now).await?;
        Ok(DeadlinesNow {
            of: rows.first().map_or(0, |row| row.of),
            tickets: rows
                .into_iter()
                .filter_map(|row| {
                    let of_ticket = deadlines.remove(&row.id)?;
                    let shown = |deadline: &TicketDeadline| {
                        deadline.nearest || deadline.state == State::Stopped
                    };
                    let deadline = of_ticket
                        .into_iter()
                        .filter(shown)
                        .max_by_key(|deadline| deadline.nearest)?;
                    Some(OpenWithDeadline {
                        number: row.number,
                        title: row.title,
                        customer_name: row.customer_name,
                        priority: row.priority,
                        deadline,
                    })
                })
                .collect(),
        })
    }
}

/// A deadline missed in the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsMissedDeadline)]
pub struct MissedDeadline {
    ticket_number: i64,
    title: String,
    /// The customer and the priority the ticket has now.
    customer_name: String,
    priority: Priority,
    kind: Kind,
    #[serde(with = "time::serde::rfc3339")]
    due_at: OffsetDateTime,
    /// When it ended; null while it has not, and is later by the minute.
    #[serde(with = "time::serde::rfc3339::option")]
    ended_at: Option<OffsetDateTime>,
    /// By how much it was late when it ended, or is now, in seconds: by the clock for one that counted
    /// at all hours, else in the hours of the SLA the ticket has now, or of the default SLA when it has
    /// none, and then 0 when none of them went by since it was due. Null when it cannot be counted in
    /// them, as when they are no hours on any day.
    late_seconds: Option<i64>,
}

/// A deadline missed as it is gone through: what it is listed by, and which it is.
#[derive(Clone, Copy)]
struct Late {
    seconds: Option<i64>,
    due_at: OffsetDateTime,
    id: i64,
}

/// Keeps the first [`LISTED`]: the latest first, then the one due first, and last those whose lateness
/// cannot be counted.
fn keep_the_latest(late: &mut Vec<Late>) {
    late.sort_unstable_by_key(|late| (Reverse(late.seconds), late.due_at, late.id));
    late.truncate(LISTED);
}

/// The deadlines that the figure of those missed in the period counts, the latest first: the first 100
/// of them. In the caller's transaction.
pub(super) async fn missed_in_period(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    now: OffsetDateTime,
) -> Result<Vec<MissedDeadline>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        due_at: OffsetDateTime,
        late_until: OffsetDateTime,
        at_all_hours: bool,
        version: Option<Uuid>,
    }
    let (_, mut counters) = counting_in(db, Hours::Sla, span.end).await?;
    let query = sqlx::query_as(concat!(
        "SELECT d.id, d.due_at, coalesce(d.ended_at, $8) AS late_until, d.at_all_hours,
                t.sla_version_id AS version
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
         WHERE ",
        deadline_counts!("$6", "$7", "$8"),
        " AND d.outcome IS DISTINCT FROM 'met' AND ",
        ticket_counts!()
    ));
    // Only the first ones are kept as they are gone through: what the core holds does not grow with
    // how many were missed.
    let mut late: Vec<Late> = Vec::with_capacity(2 * LISTED);
    let mut rows = counting!(query, access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .bind(now)
        .fetch(&mut *db);
    while let Some(row) = rows.try_next().await? {
        // Rows that are there already do not make the task wait: it lets others run every so many.
        consume_budget().await;
        let row: Row = row;
        let time = if row.at_all_hours {
            Some(row.late_until - row.due_at)
        } else {
            counters.between(row.version, row.due_at, row.late_until)
        };
        late.push(Late {
            seconds: time.map(|time| time.whole_seconds()),
            due_at: row.due_at,
            id: row.id,
        });
        if late.len() == 2 * LISTED {
            keep_the_latest(&mut late);
        }
    }
    drop(rows);
    keep_the_latest(&mut late);

    type Told = (
        i64,
        i64,
        String,
        String,
        Priority,
        Kind,
        Option<OffsetDateTime>,
    );
    let ids: Vec<i64> = late.iter().map(|late| late.id).collect();
    let told: Vec<Told> = sqlx::query_as(
        "SELECT d.id, t.number, t.title, c.name, t.priority, d.kind, d.ended_at
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
         JOIN customers c ON c.id = t.customer_id
         WHERE d.id = ANY($1)",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    let mut told: HashMap<i64, Told> = told.into_iter().map(|row| (row.0, row)).collect();
    Ok(late
        .into_iter()
        .filter_map(|late| {
            let (_, ticket_number, title, customer_name, priority, kind, ended_at) =
                told.remove(&late.id)?;
            Some(MissedDeadline {
                ticket_number,
                title,
                customer_name,
                priority,
                kind,
                due_at: late.due_at,
                ended_at,
                late_seconds: late.seconds,
            })
        })
        .collect())
}

/// Tickets counted from one kind of change in their history.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsChangedTickets)]
pub struct ChangedTickets {
    #[serde(flatten)]
    figure: Figure,
    /// The day from which such changes are all known, when the period or the one before starts earlier
    /// and a ticket counted here is older: those before count for nothing. Null when nothing is missing.
    #[schema(format = Date)]
    complete_from: Option<String>,
}

/// The tickets whose priority changed in the period, and those reopened in it after being resolved, each
/// counted once however many times it was. `known_from` says, for each, from which day that is known.
pub(super) async fn changed_tickets(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    known_from: [Option<time::Date>; 2],
) -> Result<[ChangedTickets; 2]> {
    let query = sqlx::query_as(concat!(
        "SELECT count(DISTINCT ticket_id) FILTER (WHERE of_priority AND in_period),
                count(DISTINCT ticket_id) FILTER (WHERE of_priority AND NOT in_period),
                count(DISTINCT ticket_id) FILTER (WHERE NOT of_priority AND in_period),
                count(DISTINCT ticket_id) FILTER (WHERE NOT of_priority AND NOT in_period)
         FROM (
             SELECT h.ticket_id, h.changed_at >= $7 AS in_period,
                    h.new_priority IS NOT NULL AS of_priority
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $6 AND h.changed_at < $8
               AND (h.new_priority IS NOT NULL
                    OR h.old_state = 'resolved' AND ",
        still_open!("h.new_state"),
        ") AND ",
        ticket_counts!(),
        ") changes"
    ));
    let (priority, priority_before, reopened, reopened_before): (i64, i64, i64, i64) =
        counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.starts[0])
            .bind(span.end)
            .fetch_one(db)
            .await?;
    let [priority_from, reopened_from] = known_from;
    let changed = |value: i64, before: i64, from: Option<time::Date>| ChangedTickets {
        figure: Figure::new(value, from.is_none().then_some(before)),
        complete_from: from.map(written_day),
    };
    Ok([
        changed(priority, priority_before, priority_from),
        changed(reopened, reopened_before, reopened_from),
    ])
}

/// From which day [`changed_tickets`] knows each of the two, when it is not all along.
pub(super) async fn changes_known_from(
    db: &PgPool,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<[Option<time::Date>; 2]> {
    let first = span.zone.day_at(span.before_from)?;
    let priority = migrations::priority_changes_kept_since(db).await?;
    let state = migrations::state_changes_kept_since(db).await?;
    Ok([
        complete_from(db, &span.zone, first, access, filters, priority).await?,
        complete_from(db, &span.zone, first, access, filters, state).await?,
    ])
}

/// How many of the inbox messages sorted that had a limit were sorted within it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSortedMessages)]
pub struct Sorted {
    within: i64,
    /// The messages sorted while an inbox time limit was set and could be counted. One still waiting is
    /// not among them, also when it is past the limit.
    of: i64,
    /// The share within the limit in whole hundredths, rounded down. Null when there is no such message.
    percent: Option<i64>,
}

impl Sorted {
    fn new((within, of): (i64, i64)) -> Sorted {
        Sorted {
            within,
            of,
            percent: whole_percent(within, of),
        }
    }
}

/// The inbox messages sorted in the period, beside those sorted in the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSortedMessagesFigure)]
pub struct SortedFigure {
    #[serde(flatten)]
    sorted: Sorted,
    before: Sorted,
}

/// Counts, for an agent with `access`, the messages the inbox showed them: for a limited one, those that
/// were attributed to one of their customers. The filters go by the ticket the message is on now, while
/// the agent may read it, else by the customer it was attributed to, with no topic, priority or origin.
pub(super) async fn sorted_messages(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<SortedFigure> {
    let query = sqlx::query_as(concat!(
        "SELECT count(*) FILTER (WHERE in_period AND within), count(*) FILTER (WHERE in_period),
                count(*) FILTER (WHERE NOT in_period AND within),
                count(*) FILTER (WHERE NOT in_period)
         FROM (
             SELECT m.sorted_at >= $7 AS in_period, m.sorted_at <= m.to_be_sorted_by AS within
             FROM messages m
             LEFT JOIN tickets t ON t.id = m.ticket_id
                                AND ($1::uuid[] IS NULL OR t.customer_id = ANY($1))
             WHERE m.to_be_sorted_by IS NOT NULL AND m.sorted_at >= $6 AND m.sorted_at < $8
               AND ($1::uuid[] IS NULL OR m.sorted_for_customer_id = ANY($1))
               AND ($2::uuid IS NULL OR coalesce(t.customer_id, m.sorted_for_customer_id) = $2)
               AND ",
        ticket_is_filtered!(),
        ") sorted"
    ));
    let (within, of, within_before, of_before): (i64, i64, i64, i64) =
        counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.starts[0])
            .bind(span.end)
            .fetch_one(db)
            .await?;
    Ok(SortedFigure {
        sorted: Sorted::new((within, of)),
        before: Sorted::new((within_before, of_before)),
    })
}
