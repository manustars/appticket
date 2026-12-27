//! The tickets whose priority changed in the period and those reopened in it, which say how the shares of
//! deadlines met are to be read (docs/domain-rules.md, "Statistics").

use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;

use super::{Figure, Filters, Span, complete_from};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::migrations;
use crate::slas::written_day;
// `ticket_counts!` expands to it.
use crate::topics::topic_or_under;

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
             SELECT h.ticket_id, h.changed_at >= $8 AS in_period,
                    h.new_priority IS NOT NULL AS of_priority
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $7 AND h.changed_at < $9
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
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<[Option<time::Date>; 2]> {
    let first = span.zone.day_at(span.before_from)?;
    let priority = migrations::priority_changes_kept_since(&mut *db).await?;
    let state = migrations::state_changes_kept_since(&mut *db).await?;
    Ok([
        complete_from(&mut *db, &span.zone, first, access, filters, priority).await?,
        complete_from(&mut *db, &span.zone, first, access, filters, state).await?,
    ])
}
