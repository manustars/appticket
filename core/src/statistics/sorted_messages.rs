//! The inbox messages sorted in the period, and how many of them within the inbox time limit
//! (docs/domain-rules.md, "Statistics").

use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;

use super::{Filters, Span, whole_percent};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
// `ticket_is_filtered!` expands to it.
use crate::topics::topic_or_under;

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
/// the agent may read it, else by the customer it was attributed to, with no topic, priority or
/// origin. Of an agent the page does not tell them.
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
            .fetch_one(db)
            .await?;
    Ok(SortedFigure {
        sorted: Sorted::new((within, of)),
        before: Sorted::new((within_before, of_before)),
    })
}
