//! The Customers and assets tab of the statistics (docs/domain-rules.md, "Statistics"): who and what
//! takes the work. A ticket is of one customer and links only that customer's assets and requester, so
//! that whatever is named here is within the customer access as the ticket is.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use super::times::{Hours, HoursCounted, LeftOut, SolutionsByCustomer, Time};
use super::{
    Asked, CountedFrom, Covered, Ended, Figure, Filters, Reader, Share, Span, begin_read,
    topics_told, whole_percent,
};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
// `ticket_counts!` expands to the last.
use crate::topics::{self, TicketTopic, Topic, topic_or_under};

/// The SQL condition that the ticket `t` was opened in the period, from `$7` to `$8`. Expands to a
/// literal, to put into `concat!`.
macro_rules! opened_in_period {
    () => {
        "t.created_at >= $7 AND t.created_at < $8"
    };
}

/// How many requesters, and how many assets, the tab lists at most: the first ones, beside how many
/// there are in all.
const LISTED: i64 = 100;

/// The Customers and assets tab of the statistics: who and what takes the work.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsCustomers)]
pub struct CustomersFigures {
    #[serde(flatten)]
    covered: Covered,
    /// The hours that the times to the solution are counted in. Null while `times_told` is false.
    hours: Option<HoursCounted>,
    /// The customers with a ticket opened in the period.
    customers_with_ticket: Figure,
    /// The tickets opened in the period that link an asset now, one or several.
    tickets_with_asset: PartOfOpenedFigure,
    /// The tickets opened in the period that requesters opened in the portal.
    tickets_from_portal: PartOfOpenedFigure,
    /// The tickets opened in the period that add-ons opened.
    tickets_from_addons: PartOfOpenedFigure,
    /// The customers with a ticket opened or resolved in the period, one open now or a deadline that
    /// counts in the period: the one with the most tickets opened first, then by name. While
    /// `times_told` is false a deadline alone brings none.
    by_customer: Vec<TicketsOfCustomer>,
    /// The tickets resolved in the period that are in no customer's time to the solution. Null while
    /// `times_told` is false.
    solutions_left_out: Option<LeftOut>,
    /// The tickets opened in the period by the topic they have now, those with a ticket: the one with
    /// the most first. A ticket counts under its topic and under each above it, up to the one the
    /// figures are filtered on; those without a topic are last.
    by_topic: Vec<OpenedOnTopic>,
    requesters: MostRequesters,
    assets: MostAssets,
}

/// How many of the tickets opened are of a kind.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsPartOfOpened)]
pub struct PartOfOpened {
    tickets: i64,
    /// All the tickets opened.
    of: i64,
    /// The share of them in whole hundredths, rounded down. Null when none was opened.
    percent: Option<i64>,
}

impl PartOfOpened {
    fn new(tickets: i64, of: i64) -> PartOfOpened {
        PartOfOpened {
            tickets,
            of,
            percent: whole_percent(tickets, of),
        }
    }
}

/// How many of the tickets opened in the period are of a kind, beside those of the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsPartOfOpenedFigure)]
pub struct PartOfOpenedFigure {
    #[serde(flatten)]
    part: PartOfOpened,
    before: PartOfOpened,
}

/// The tickets of a customer.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTicketsOfCustomer)]
pub struct TicketsOfCustomer {
    id: Uuid,
    name: String,
    /// Whether the customer was offboarded: its past stays.
    offboarded: bool,
    /// In the period.
    opened: i64,
    /// In the period, as the Overview counts them.
    resolved: i64,
    /// Open or waiting when the figures are read, whatever the period.
    open_now: i64,
    /// The time to the solution of those resolved in the period. Null while `times_told` is false.
    solution: Option<Time>,
    /// The share to respect for this customer, in hundredths: its own, or the installation's.
    to_respect_percent: i16,
    /// The deadlines that count in the period, of first responses and of solutions together. Null while
    /// `times_told` is false.
    deadlines: Option<Share>,
}

/// The tickets opened with a topic or one under it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOpenedOnTopic)]
pub struct OpenedOnTopic {
    /// Null for the tickets without one.
    topic: Option<TicketTopic>,
    tickets: i64,
}

/// The requesters of the tickets opened in the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsMostRequesters)]
pub struct MostRequesters {
    /// How many there are.
    of: i64,
    /// The first 100 of them: the one with the most tickets first, then by name or address.
    requesters: Vec<RequesterWithTickets>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = StatisticsRequesterWithTickets)]
pub struct RequesterWithTickets {
    id: Uuid,
    name: Option<String>,
    /// The first registered of their addresses; none for a departed requester whose addresses passed
    /// to others.
    address: Option<String>,
    /// Whether they left their customer.
    departed: bool,
    customer_name: String,
    tickets: i64,
    #[serde(skip)]
    of: i64,
}

/// The assets linked to the tickets opened in the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsMostAssets)]
pub struct MostAssets {
    /// How many there are.
    of: i64,
    /// The first 100 of them: the one with the most tickets first, then by name. A ticket that links
    /// several counts for each.
    assets: Vec<AssetWithTickets>,
}

#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = StatisticsAssetWithTickets)]
pub struct AssetWithTickets {
    id: Uuid,
    name: String,
    kind: String,
    /// Whether it was retired: it stays on its tickets.
    retired: bool,
    customer_name: String,
    tickets: i64,
    #[serde(skip)]
    of: i64,
}

/// The tickets opened in the period, or in the one before.
#[derive(Default, sqlx::FromRow)]
struct OpenedRow {
    in_period: bool,
    customers: i64,
    tickets: i64,
    with_asset: i64,
    from_portal: i64,
    from_addons: i64,
}

#[derive(sqlx::FromRow)]
struct CustomerRow {
    id: Uuid,
    name: String,
    offboarded: bool,
    opened: i64,
    resolved: i64,
    open_now: i64,
    met: i64,
    missed: i64,
    to_respect_percent: i16,
}

pub async fn customers(
    db: &PgPool,
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    hours: Hours,
    now: OffsetDateTime,
) -> Result<CustomersFigures> {
    let access = reader.access;
    let from = CountedFrom::ChangesOfState(access, filters);
    let (mut tx, span) = begin_read(db, reader, asked, filters, from, now).await?;
    let [opened, before] = opened_in(&mut tx, access, filters, &span).await?;
    let rows = by_customer(&mut tx, access, filters, &span, now).await?;
    let times_told = span.covered.times_told;
    let solutions = if times_told {
        Some(SolutionsByCustomer::read(&mut tx, access, filters, &span, hours).await?)
    } else {
        None
    };
    let on_topics = opened_on_topics(&mut tx, access, filters, &span).await?;
    let topics = topics::list(&mut *tx).await?;
    let requesters = most_requesters(&mut tx, access, filters, &span).await?;
    let assets = most_assets(&mut tx, access, filters, &span).await?;
    tx.commit().await?;

    let part = |of: fn(&OpenedRow) -> i64| PartOfOpenedFigure {
        part: PartOfOpened::new(of(&opened), opened.tickets),
        before: PartOfOpened::new(of(&before), before.tickets),
    };
    Ok(CustomersFigures {
        covered: span.covered,
        // When a ticket was opened is always known, so these are compared with any period before.
        customers_with_ticket: Figure::new(opened.customers, Some(before.customers)),
        tickets_with_asset: part(|row| row.with_asset),
        tickets_from_portal: part(|row| row.from_portal),
        tickets_from_addons: part(|row| row.from_addons),
        by_customer: rows
            .into_iter()
            .map(|row| TicketsOfCustomer {
                solution: solutions.as_ref().map(|solutions| solutions.of(row.id)),
                deadlines: times_told.then(|| {
                    let (met, missed) = (row.met, row.missed);
                    Ended { met, missed }.share(row.to_respect_percent)
                }),
                id: row.id,
                name: row.name,
                offboarded: row.offboarded,
                opened: row.opened,
                resolved: row.resolved,
                open_now: row.open_now,
                to_respect_percent: row.to_respect_percent,
            })
            .collect(),
        solutions_left_out: solutions.as_ref().map(SolutionsByCustomer::left_out),
        hours: solutions.map(|solutions| solutions.hours),
        by_topic: by_topic(topics, filters.topic, &on_topics),
        requesters,
        assets,
    })
}

/// The tickets opened in the period, and those opened in the one before.
async fn opened_in(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<[OpenedRow; 2]> {
    let query = sqlx::query_as(concat!(
        "SELECT t.created_at >= $8 AS in_period, count(DISTINCT t.customer_id) AS customers,
                count(*) AS tickets,
                count(*) FILTER (WHERE EXISTS (SELECT 1 FROM ticket_assets l
                                               WHERE l.ticket_id = t.id)) AS with_asset,
                count(*) FILTER (WHERE t.origin = 'portal') AS from_portal,
                count(*) FILTER (WHERE t.origin = 'addon') AS from_addons
         FROM tickets t
         WHERE t.created_at >= $7 AND t.created_at < $9 AND ",
        ticket_counts!(),
        " GROUP BY 1"
    ));
    let mut rows: Vec<OpenedRow> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(span.starts[0])
        .bind(span.end)
        .fetch_all(db)
        .await?;
    Ok([true, false].map(|in_period| {
        let at = rows.iter().position(|row| row.in_period == in_period);
        at.map(|at| rows.swap_remove(at)).unwrap_or_default()
    }))
}

/// The customers there is something to tell of, in the order they are told.
async fn by_customer(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    now: OffsetDateTime,
) -> Result<Vec<CustomerRow>> {
    let query = sqlx::query_as(concat!(
        "WITH counted AS (
             SELECT t.customer_id,
                    count(*) FILTER (WHERE ",
        opened_in_period!(),
        ") AS opened, 0 AS resolved, count(*) FILTER (WHERE ",
        still_open!("t.state"),
        ") AS open_now, 0 AS met, 0 AS missed
             FROM tickets t
             WHERE (",
        opened_in_period!(),
        " OR ",
        still_open!("t.state"),
        ") AND ",
        ticket_counts!(),
        " GROUP BY t.customer_id
             UNION ALL
             SELECT t.customer_id, 0, count(*), 0, 0, 0
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $7 AND h.changed_at < $8 AND ",
        solution_stands!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.customer_id
             UNION ALL
             SELECT t.customer_id, 0, 0, 0, count(*) FILTER (WHERE d.outcome = 'met'),
                    count(*) FILTER (WHERE d.outcome IS DISTINCT FROM 'met')
             FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
             WHERE $10 AND ",
        deadline_counts!("$7", "$8", "$9"),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.customer_id
         ), summed AS (
             SELECT customer_id, sum(opened)::bigint AS opened, sum(resolved)::bigint AS resolved,
                    sum(open_now)::bigint AS open_now, sum(met)::bigint AS met,
                    sum(missed)::bigint AS missed
             FROM counted GROUP BY customer_id
         )
         SELECT c.id, c.name, c.offboarded_at IS NOT NULL AS offboarded, n.opened, n.resolved,
                n.open_now, n.met, n.missed,
                coalesce(c.deadlines_to_respect_percent, s.deadlines_to_respect_percent)
                    AS to_respect_percent
         FROM summed n JOIN customers c ON c.id = n.customer_id CROSS JOIN installation_settings s
         ORDER BY n.opened DESC, lower(c.name), c.id"
    ));
    Ok(counting!(query, access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .bind(now)
        .bind(span.covered.times_told)
        .fetch_all(db)
        .await?)
}

/// How many tickets opened in the period have each topic, itself and not one under it.
async fn opened_on_topics(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<HashMap<Option<Uuid>, i64>> {
    let query = sqlx::query_as(concat!(
        "SELECT t.topic_id, count(*) FROM tickets t
         WHERE ",
        opened_in_period!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.topic_id"
    ));
    let rows: Vec<(Option<Uuid>, i64)> = counting!(query, access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .fetch_all(db)
        .await?;
    Ok(rows.into_iter().collect())
}

/// The topics of `list` with a ticket, by the tickets `opened` on each.
fn by_topic(
    list: Vec<Topic>,
    filtered: Option<Uuid>,
    opened: &HashMap<Option<Uuid>, i64>,
) -> Vec<OpenedOnTopic> {
    let on = |topic: Option<Uuid>| opened.get(&topic).copied().unwrap_or(0);
    let mut told: Vec<OpenedOnTopic> = topics_told(list, filtered)
        .into_iter()
        .map(|(topic, ids)| OpenedOnTopic {
            topic: Some(topic),
            tickets: ids.into_iter().map(|id| on(Some(id))).sum(),
        })
        .collect();
    // Those with as many stay in the order of the list, a topic before those under it.
    told.sort_by_key(|row| std::cmp::Reverse(row.tickets));
    told.push(OpenedOnTopic {
        topic: None,
        tickets: on(None),
    });
    told.retain(|row| row.tickets > 0);
    told
}

async fn most_requesters(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<MostRequesters> {
    let query = sqlx::query_as(concat!(
        "SELECT r.id, r.name, a.address, r.departed_at IS NOT NULL AS departed,
                c.name AS customer_name, n.tickets, n.of
         FROM (
             SELECT t.requester_id, count(*) AS tickets, count(*) OVER () AS of FROM tickets t
             WHERE t.requester_id IS NOT NULL AND ",
        opened_in_period!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.requester_id
         ) n JOIN requesters r ON r.id = n.requester_id JOIN customers c ON c.id = r.customer_id
         LEFT JOIN LATERAL (
             SELECT ra.address FROM requester_addresses ra WHERE ra.requester_id = r.id
             ORDER BY ra.created_at, ra.address LIMIT 1) a ON true
         ORDER BY n.tickets DESC, lower(coalesce(r.name, a.address)), r.id LIMIT $9"
    ));
    let requesters: Vec<RequesterWithTickets> = counting!(query, access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .bind(LISTED)
        .fetch_all(db)
        .await?;
    Ok(MostRequesters {
        of: requesters.first().map_or(0, |row| row.of),
        requesters,
    })
}

async fn most_assets(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<MostAssets> {
    let query = sqlx::query_as(concat!(
        "SELECT a.id, a.name, k.name AS kind, a.retired_at IS NOT NULL AS retired,
                c.name AS customer_name, n.tickets, n.of
         FROM (
             SELECT l.asset_id, count(*) AS tickets, count(*) OVER () AS of
             FROM ticket_assets l JOIN tickets t ON t.id = l.ticket_id
             WHERE ",
        opened_in_period!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY l.asset_id
         ) n JOIN assets a ON a.id = n.asset_id JOIN asset_kinds k ON k.id = a.kind_id
         JOIN customers c ON c.id = a.customer_id
         ORDER BY n.tickets DESC, lower(a.name), a.id LIMIT $9"
    ));
    let assets: Vec<AssetWithTickets> = counting!(query, access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .bind(LISTED)
        .fetch_all(db)
        .await?;
    Ok(MostAssets {
        of: assets.first().map_or(0, |row| row.of),
        assets,
    })
}
