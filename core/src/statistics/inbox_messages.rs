//! The inbox messages sorted in the period, how many of them within the inbox time limit, and those past it
//! that still wait (docs/domain-rules.md, "Statistics").

use serde::Serialize;
use sqlx::PgConnection;
use time::OffsetDateTime;
use utoipa::ToSchema;

use super::{Filters, Span, whole_percent};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::inbox_time_limit;
// `ticket_is_filtered!` expands to it.
use crate::topics::topic_or_under;
use crate::triage::{attributed_customer, shown_in_the_inbox};

/// Some inbox messages, and how many of them were sorted within the inbox time limit.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsInboxMessages)]
pub struct InboxMessages {
    /// Those sorted within the limit there was as each was sorted.
    within: i64,
    /// Those sorted while an inbox time limit was set and could be counted. In the period asked for, those
    /// that `still_waiting` counts too. One that waits within the limit is not among them.
    of: i64,
    /// The share within the limit in whole hundredths, rounded down. Null when there is no such message.
    percent: Option<i64>,
}

impl InboxMessages {
    fn new(within: i64, of: i64) -> InboxMessages {
        InboxMessages {
            within,
            of,
            percent: whole_percent(within, of),
        }
    }
}

/// The inbox messages of the period, beside those of the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsInboxMessagesFigure)]
pub struct InboxFigure {
    #[serde(flatten)]
    messages: InboxMessages,
    /// How many of those not sorted in time still wait in the inbox past the limit, as the figures are
    /// read. They count today: null when today is not in the period.
    still_waiting: Option<i64>,
    /// Only messages sorted, also when today is in the period before.
    before: InboxMessages,
}

/// Counts, for an agent with `access`, the messages the inbox showed them, and at `now` those it shows
/// them: for a limited one, those attributed to one of their customers. The filters go by the ticket the
/// message is on now, while the agent may read it, else by the customer it was attributed to, or is
/// while it waits, with no topic, priority or origin. Of an agent the page does not tell them.
pub(super) async fn inbox_messages(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    now: OffsetDateTime,
) -> Result<InboxFigure> {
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
        ") messages"
    ));
    let (within, sorted, within_before, sorted_before): (i64, i64, i64, i64) =
        counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.starts[0])
            .bind(span.end)
            .fetch_one(&mut *db)
            .await?;
    let still_waiting = if span.starts[0] <= now && now < span.end {
        Some(waiting_past_the_limit(db, access, filters, now).await?)
    } else {
        None
    };
    Ok(InboxFigure {
        messages: InboxMessages::new(within, sorted + still_waiting.unwrap_or(0)),
        still_waiting,
        before: InboxMessages::new(within_before, sorted_before),
    })
}

/// How many messages that wait in the inbox are past the limit at `now`, as the inbox says of each it
/// lists: of all that wait, also beyond the oldest ones it lists at a time.
async fn waiting_past_the_limit(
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
    let (_, past) = limit.near_and_past(&arrived, now);
    Ok(past as i64)
}
