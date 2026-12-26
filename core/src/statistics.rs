//! Statistics (docs/domain-rules.md, "Statistics"; ADR 0021): figures counted again at each read
//! from what the core keeps, never stored, over a period and within the reading agent's customer
//! access.
//!
//! What every figure is read by is here once: the period and the one before it (`Span`), as days in
//! the installation's time zone, and the tickets the page is narrowed to (`ticket_counts!`). The
//! figures of a tab are a read of their own.

use serde::Serialize;
use sqlx::PgPool;
use time::{Date, Month, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::customer_access::CustomerAccess;
use crate::error::{Result, rule};
use crate::migrations;
use crate::slas::{self, written_day};
use crate::tickets::{Priority, TicketOrigin};
use crate::topics::topic_or_under;
use crate::working_time::TimeZone;

/// The years a period can be in: far more than any help desk has tickets of, and few enough for
/// the days before and after them to be dates too.
const YEARS: std::ops::RangeInclusive<i32> = 2000..=2999;

/// The longest period, in years.
const MAX_YEARS: i32 = 3;

/// The period asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// So many days, of which today is the last.
    LastDays(u16),
    /// The twelve months that end today.
    LastTwelveMonths,
    /// From a day to another, both included.
    Between(Date, Date),
}

/// A period: from the first to the last of its days, both included, in the installation's time
/// zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Days {
    from: Date,
    to: Date,
}

impl Days {
    fn asked(asked: Asked, today: Date) -> Result<Days> {
        let since = |from: Option<Date>| Days {
            from: from.unwrap_or(today),
            to: today,
        };
        Ok(match asked {
            Asked::LastDays(days) => {
                since(today.checked_sub(time::Duration::days(i64::from(days.saturating_sub(1)))))
            }
            // The day after the same day of the year before, or after 28 February when the year
            // before has no such day.
            Asked::LastTwelveMonths => since(
                Date::from_calendar_date(today.year() - 1, today.month(), today.day())
                    .or_else(|_| Date::from_calendar_date(today.year() - 1, Month::February, 28))
                    .ok()
                    .and_then(Date::next_day),
            ),
            Asked::Between(from, to) => {
                if !YEARS.contains(&from.year()) || !YEARS.contains(&to.year()) {
                    return rule(format!(
                        "a period is within the years {} to {}",
                        YEARS.start(),
                        YEARS.end()
                    ));
                }
                if to < from {
                    return rule("a period ends on the day it starts or after it");
                }
                let same_day_later = (from.year() + MAX_YEARS, from.month() as u8, from.day());
                if (to.year(), to.month() as u8, to.day()) >= same_day_later {
                    return rule(format!("a period is of at most {MAX_YEARS} years"));
                }
                Days { from, to }
            }
        })
    }

    /// The period of as many days that ends the day before this one starts.
    fn before(self) -> Option<Days> {
        let to = self.from.previous_day()?;
        Some(Days {
            from: to.checked_sub(self.to - self.from)?,
            to,
        })
    }

    fn period(self) -> Period {
        Period {
            from: written_day(self.from),
            to: written_day(self.to),
        }
    }
}

/// A period as the API says it: its first and its last day, both included, in the installation's
/// time zone.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsPeriod)]
pub struct Period {
    /// `2026-11-27`.
    #[schema(format = Date)]
    from: String,
    #[schema(format = Date)]
    to: String,
}

/// Which tickets are counted, beside those of the customer access: together, all the filters
/// apply. Each is of the ticket as it is now, as in the ticket list.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filters {
    pub customer: Option<Uuid>,
    /// The tickets with this topic or one under it.
    pub topic: Option<Uuid>,
    pub priority: Option<Priority>,
    pub origin: Option<TicketOrigin>,
}

/// The SQL condition that the ticket `t` is among those counted: `$1` is the customer access and
/// `$2` to `$5` the [`Filters`], as [`counting`] binds them. Expands to a literal, to put into
/// `concat!`.
macro_rules! ticket_counts {
    () => {
        concat!(
            "($1::uuid[] IS NULL OR t.customer_id = ANY($1))
             AND ($2::uuid IS NULL OR t.customer_id = $2)
             AND ($3::text IS NULL OR t.priority = $3)
             AND ($4::text IS NULL OR t.origin = $4)
             AND ",
            topic_or_under!("t.topic_id", "$5")
        )
    };
}

/// A query with the parameters of `ticket_counts!` bound; its own start at `$6`.
///
/// It is planned each time it runs, not kept prepared on its connection: after a few runs the
/// database would take one plan for any parameters, which for these conditions, each of which may
/// not narrow, expects hardly a ticket and is many times slower on a large help desk. Planning takes
/// far less than counting.
macro_rules! counting {
    ($query:expr, $access:expr, $filters:expr) => {
        $query
            .bind($access.narrowing())
            .bind($filters.customer)
            .bind($filters.priority)
            .bind($filters.origin)
            .bind($filters.topic)
            .persistent(false)
    };
}

/// A figure over the period, beside the same over the period before, which has as many days and
/// ends where the period starts.
#[derive(Debug, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = StatisticsFigure)]
pub struct Figure {
    value: i64,
    /// Over the period before; null when it cannot be known, as that period starts before the
    /// day from which the figures are complete.
    before: Option<i64>,
    /// The change from the period before, in hundredths of what it was then, rounded: 50 for half
    /// as many again, -100 for none left and never otherwise. Null without a figure before, or when it was zero.
    change_percent: Option<i64>,
}

impl Figure {
    fn new(value: i64, before: Option<i64>) -> Figure {
        Figure {
            value,
            before,
            change_percent: before.filter(|before| *before > 0).map(|before| {
                // Halves away from zero, as people round; but a few left of many are not none.
                let (change, half) = ((value - before) * 100, before / 2);
                let percent = (change + if change < 0 { -half } else { half }) / before;
                if value > 0 { percent.max(-99) } else { percent }
            }),
        }
    }
}

/// What the figures of a tab are of, which the read of every tab says beside them.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsCovered)]
pub struct Covered {
    period: Period,
    /// The period each figure is compared with.
    period_before: Period,
    /// The day from which the figures are complete, when the period or the one before starts
    /// earlier: the first whole day on which the core kept every change of a ticket's state. A
    /// ticket resolved before is counted as opened only. Null when nothing is missing, as when no
    /// ticket counted here was opened before the core kept them.
    #[schema(format = Date)]
    complete_from: Option<String>,
}

/// A period to count in and the one before it: as the instants that a query binds, and as the
/// answer says them.
///
/// Each goes from the first instant of a day to that of the day after its last, so that the two
/// have nothing between them and share nothing.
struct Span {
    /// Where the period before starts.
    before_from: OffsetDateTime,
    /// Where the period before ends and the period starts.
    from: OffsetDateTime,
    /// Where the period ends, which is no instant of its own.
    end: OffsetDateTime,
    covered: Covered,
}

impl Span {
    /// The span of the period `asked` for at `now`; whether its figures are complete is of the
    /// tickets that `access` and `filters` leave.
    async fn asked(
        db: &PgPool,
        access: &CustomerAccess,
        asked: Asked,
        filters: Filters,
        now: OffsetDateTime,
    ) -> Result<Span> {
        let zone = slas::installation_time_zone(db).await?;
        let days = Days::asked(asked, zone.day_at(now)?)?;
        let Some(before) = days.before() else {
            return rule("a period has a period of the same length before it");
        };
        let Some(after) = days.to.next_day() else {
            return rule("a period ends on a day that has another after it");
        };
        let complete_from = complete_from(db, &zone, before.from, access, filters).await?;
        Ok(Span {
            before_from: zone.start_of(before.from)?,
            from: zone.start_of(days.from)?,
            end: zone.start_of(after)?,
            covered: Covered {
                period: days.period(),
                period_before: before.period(),
                complete_from: complete_from.map(written_day),
            },
        })
    }
}

/// The first tab of the statistics: how many tickets come in and how many are solved.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOverview)]
pub struct Overview {
    #[serde(flatten)]
    covered: Covered,
    /// The tickets opened in the period.
    opened: Figure,
    /// The tickets whose last solution is in the period and still stands. One reopened since is
    /// not among them until it is resolved again; one closed after it was resolved is, and one
    /// closed without being resolved never is.
    resolved: Figure,
}

pub async fn overview(
    db: &PgPool,
    access: &CustomerAccess,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<Overview> {
    let span = Span::asked(db, access, asked, filters, now).await?;
    let query = sqlx::query_as(concat!(
        // A solution stands while the ticket leaves Resolved for Closed only.
        "WITH opened AS (
             SELECT count(*) FILTER (WHERE t.created_at >= $7) AS value,
                    count(*) FILTER (WHERE t.created_at < $7) AS before
             FROM tickets t
             WHERE t.created_at >= $6 AND t.created_at < $8 AND ",
        ticket_counts!(),
        "), resolved AS (
             SELECT count(*) FILTER (WHERE h.changed_at >= $7) AS value,
                    count(*) FILTER (WHERE h.changed_at < $7) AS before
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.new_state = 'resolved' AND h.changed_at >= $6 AND h.changed_at < $8
               AND NOT EXISTS (SELECT 1 FROM ticket_history later
                               WHERE later.ticket_id = h.ticket_id AND later.id > h.id
                                 AND later.new_state <> 'closed')
               AND ",
        ticket_counts!(),
        ")
         SELECT opened.value, opened.before, resolved.value, resolved.before
         FROM opened, resolved"
    ));
    let (opened, opened_before, resolved, resolved_before): (i64, i64, i64, i64) =
        counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.from)
            .bind(span.end)
            .fetch_one(db)
            .await?;
    // The history is needed whole to compare what is counted from it.
    let compared = span.covered.complete_from.is_none();
    Ok(Overview {
        covered: span.covered,
        opened: Figure::new(opened, Some(opened_before)),
        resolved: Figure::new(resolved, compared.then_some(resolved_before)),
    })
}

/// The first whole day on which the core kept every change of a ticket's state, when it comes after
/// `first`, the first day counted; none when no ticket counted here is older than that, so that
/// nothing of theirs is missing.
async fn complete_from(
    db: &PgPool,
    zone: &TimeZone,
    first: Date,
    access: &CustomerAccess,
    filters: Filters,
) -> Result<Option<Date>> {
    let Some(since) = migrations::state_changes_kept_since(db).await? else {
        return Ok(None);
    };
    let mut day = zone.day_at(since)?;
    if zone.start_of(day)? < since {
        day = day.next_day().unwrap_or(day);
    }
    // The tickets are looked through only for a period that starts early enough.
    if first >= day {
        return Ok(None);
    }
    let query = sqlx::query_scalar(concat!(
        "SELECT EXISTS (SELECT 1 FROM tickets t WHERE t.created_at < $6 AND ",
        ticket_counts!(),
        ")"
    ));
    let older_tickets: bool = counting!(query, access, filters)
        .bind(since)
        .fetch_one(db)
        .await?;
    Ok(older_tickets.then_some(day))
}
