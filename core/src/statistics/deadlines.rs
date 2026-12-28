//! The deadlines the SLA tab lists beside the shares of those met (docs/domain-rules.md, "Statistics"):
//! the open tickets with their nearest deadline, and the deadlines missed one by one.

use std::cmp::Reverse;
use std::collections::HashMap;

use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use tokio::task::coop::consume_budget;
use utoipa::ToSchema;
use uuid::Uuid;

use super::times::{Hours, counting_in};
use super::{Filters, Span};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::parents::ticket_is_parent;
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
        " ORDER BY due.due_at NULLS LAST, t.number LIMIT $7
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
    /// Whether it is a parent ticket, which requesters never see: its title can name other customers.
    parent: bool,
    /// The customer and the priority the ticket has now.
    customer_name: String,
    priority: Priority,
    kind: Kind,
    #[serde(with = "time::serde::rfc3339")]
    due_at: OffsetDateTime,
    /// When it ended; null while it has not, and how late it is still grows.
    #[serde(with = "time::serde::rfc3339::option")]
    ended_at: Option<OffsetDateTime>,
    /// By how much it was late when it ended, or is now, in seconds, a part of one counting whole: by
    /// the clock for one that counted at all hours, else in the hours of the SLA it was given by, as
    /// that read then, whatever SLA the ticket has now. 0 only when none of those hours went by since
    /// it was due; null when it cannot be counted in them, as when they are no hours on any day.
    late_seconds: Option<i64>,
    /// Whether that is by the clock.
    at_all_hours: bool,
}

/// A deadline missed as it is gone through: what it is listed by, and which it is.
#[derive(Clone, Copy)]
struct Late {
    seconds: Option<i64>,
    due_at: OffsetDateTime,
    id: i64,
}

/// Keeps the first [`LISTED`]: the most late first, then the one due first, and last those whose lateness
/// cannot be counted.
fn keep_the_most_late(late: &mut Vec<Late>) {
    late.sort_unstable_by_key(|late| (Reverse(late.seconds), late.due_at, late.id));
    late.truncate(LISTED);
}

/// The seconds of `time`, a part of one counting as a whole one: a deadline late by less than a second is
/// late.
fn seconds_begun(time: Duration) -> i64 {
    time.whole_seconds() + i64::from(time.subsec_nanoseconds() > 0)
}

/// The deadlines that the figure of those missed in the period counts, the most late first: the first
/// 100 of them. In the caller's transaction.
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
        "SELECT d.id, d.due_at, coalesce(d.ended_at, $9) AS late_until, d.at_all_hours,
                d.sla_version_id AS version
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
         WHERE ",
        deadline_counts!("$7", "$8", "$9"),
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
            seconds: time.map(seconds_begun),
            due_at: row.due_at,
            id: row.id,
        });
        if late.len() == 2 * LISTED {
            keep_the_most_late(&mut late);
        }
    }
    drop(rows);
    keep_the_most_late(&mut late);

    #[derive(sqlx::FromRow)]
    struct Told {
        id: i64,
        ticket_number: i64,
        title: String,
        parent: bool,
        customer_name: String,
        priority: Priority,
        kind: Kind,
        ended_at: Option<OffsetDateTime>,
        at_all_hours: bool,
    }
    let ids: Vec<i64> = late.iter().map(|late| late.id).collect();
    let told: Vec<Told> = sqlx::query_as(concat!(
        "SELECT d.id, t.number AS ticket_number, t.title, ",
        ticket_is_parent!(),
        " AS parent, c.name AS customer_name, t.priority, d.kind, d.ended_at, d.at_all_hours
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
         JOIN customers c ON c.id = t.customer_id
         WHERE d.id = ANY($1)"
    ))
    .bind(ids)
    .fetch_all(db)
    .await?;
    let mut told: HashMap<i64, Told> = told.into_iter().map(|row| (row.id, row)).collect();
    Ok(late
        .into_iter()
        .filter_map(|late| {
            let told = told.remove(&late.id)?;
            Some(MissedDeadline {
                ticket_number: told.ticket_number,
                title: told.title,
                parent: told.parent,
                customer_name: told.customer_name,
                priority: told.priority,
                kind: told.kind,
                due_at: late.due_at,
                ended_at: told.ended_at,
                late_seconds: late.seconds,
                at_all_hours: told.at_all_hours,
            })
        })
        .collect())
}
