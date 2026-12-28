//! The inbox messages sorted in the period, how many of them within the inbox time limit, and those past it
//! that still wait (docs/domain-rules.md, "Statistics").

use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::{Filters, Span, whole_percent};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::inbox_time_limit::{self, State};
// `ticket_is_filtered!` expands to it.
use crate::topics::topic_or_under;
use crate::triage::{attributed_customer, shown_in_the_inbox};

/// How many of the inbox messages that had a limit were sorted within it: of those sorted, and of those
/// that still wait past it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSortedMessages)]
pub struct Sorted {
    within: i64,
    /// The messages sorted while an inbox time limit was set and could be counted, and those that
    /// `still_waiting` counts. One that waits within the limit is not among them.
    of: i64,
    /// The share within the limit in whole hundredths, rounded down. Null when there is no such message.
    percent: Option<i64>,
    /// How many of the late ones, which are `of` less `within`, still wait in the inbox as the figures
    /// are read. They count today: null for a period that today is not in, and so for the period
    /// before, unless the one asked for starts after today.
    still_waiting: Option<i64>,
}

impl Sorted {
    fn new(within: i64, sorted: i64, still_waiting: Option<i64>) -> Sorted {
        let of = sorted + still_waiting.unwrap_or(0);
        Sorted {
            within,
            of,
            percent: whole_percent(within, of),
            still_waiting,
        }
    }
}

/// The inbox messages of the period, beside those of the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSortedMessagesFigure)]
pub struct SortedFigure {
    #[serde(flatten)]
    sorted: Sorted,
    /// Late messages that wait now are told of the period that today is in alone. How many were waiting
    /// as an earlier period ended is not told: each counts in the one it was sorted in.
    before: Sorted,
}

/// Counts, for an agent with `access`, the messages the inbox showed them, and at `now` those it shows
/// them: for a limited one, those attributed to one of their customers. The filters go by the ticket the
/// message is on now, while the agent may read it, else by the customer it was attributed to, or is
/// while it waits, with no topic, priority or origin. Of an agent the page does not tell them.
pub(super) async fn sorted_messages(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    now: OffsetDateTime,
) -> Result<SortedFigure> {
    let query = sqlx::query_as(concat!(
        "SELECT count(*) FILTER (WHERE in_period AND within), count(*) FILTER (WHERE in_period),
                count(*) FILTER (WHERE NOT in_period AND within),
                count(*) FILTER (WHERE NOT in_period)
         FROM (
             SELECT m.sorted_at >= $8 AS in_period, m.sorted_at <= m.to_be_sorted_by AS within
             FROM messages m
             LEFT JOIN tickets t ON t.id = m.ticket_id
                                AND ($1::uuid[] IS NULL OR t.customer_id = ANY($1))
             WHERE m.to_be_sorted_by IS NOT NULL AND m.sorted_at >= $7 AND m.sorted_at < $9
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
            .fetch_one(&mut *db)
            .await?;
    let today_is_in = |from: OffsetDateTime, end: OffsetDateTime| from <= now && now < end;
    let in_period = today_is_in(span.starts[0], span.end);
    let in_before = today_is_in(span.before_from, span.starts[0]);
    let late = if in_period || in_before {
        late_and_waiting(db, access, filters, now).await?
    } else {
        0
    };
    Ok(SortedFigure {
        sorted: Sorted::new(within, of, in_period.then_some(late)),
        before: Sorted::new(within_before, of_before, in_before.then_some(late)),
    })
}

/// How many messages that wait in the inbox are past the limit at `now`, as the inbox says of each it
/// lists: of all that wait, also beyond the oldest ones it lists at a time.
async fn late_and_waiting(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<i64> {
    let Some(limit) = inbox_time_limit::counted(&mut *db).await? else {
        return Ok(0);
    };
    // On no ticket yet, `t` is none of them: with a filter by what a ticket is, no message counts.
    let query = sqlx::query_scalar(concat!(
        "SELECT m.created_at
         FROM messages m LEFT JOIN tickets t ON t.id = m.ticket_id
         WHERE ",
        shown_in_the_inbox!(),
        " AND ($2::uuid IS NULL OR ",
        attributed_customer!(),
        " = $2) AND ",
        ticket_is_filtered!()
    ));
    let arrived: Vec<OffsetDateTime> = counting!(query, access, filters).fetch_all(db).await?;
    let late = arrived
        .iter()
        .filter(|at| limit.state(**at, now) == Some(State::Past));
    Ok(late.count() as i64)
}
