//! Statistics (docs/domain-rules.md, "Statistics"; ADR 0021): figures counted again at each read
//! from what the core keeps, never stored, over a period and within the reading agent's customer
//! access.
//!
//! What every figure is read by is here once: the period, its buckets and the period before it
//! (`Span`), as days in the installation's time zone, and the tickets the page is narrowed to
//! (`ticket_counts!`). The figures of a tab are a read of their own.

use std::cmp::Reverse;
use std::collections::HashMap;

use serde::Serialize;
use sqlx::PgPool;
use time::{Date, Month, OffsetDateTime, Weekday};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::customer_access::CustomerAccess;
use crate::error::{Result, rule};
use crate::migrations;
use crate::parents::ticket_is_parent;
use crate::proposals::{self, proposal_names_only_within};
use crate::remote_access::View;
use crate::slas::{self, Times, written_day};
use crate::ticket_deadlines::Kind;
use crate::tickets::{Priority, TicketOrigin, message_shown};
use crate::topics::topic_or_under;
use crate::triage::attributed_customer;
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

    /// How long the buckets of the period are, by how many days it has.
    fn bucket_size(self) -> BucketSize {
        match (self.to - self.from).whole_days() + 1 {
            0..=31 => BucketSize::Day,
            32..=182 => BucketSize::Week,
            _ => BucketSize::Month,
        }
    }

    /// The days, weeks or months of the period in order, each cut to its days that are in it, and
    /// whether none was cut off.
    fn buckets(self, size: BucketSize) -> Vec<(Days, bool)> {
        let mut buckets = Vec::new();
        let mut next = Some(self.from);
        while let Some(from) = next.filter(|from| *from <= self.to) {
            let last = size.last_day(from);
            let to = last.min(self.to);
            buckets.push((Days { from, to }, size.starts_on(from) && to == last));
            next = to.next_day();
        }
        buckets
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

/// How the figures over time are told: by day up to 31 days, by week up to 26 weeks and by month
/// beyond. Weeks go from Monday to Sunday, and months are the calendar's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
#[schema(as = StatisticsBucketSize)]
pub enum BucketSize {
    Day,
    Week,
    Month,
}

impl BucketSize {
    /// Whether a whole one starts on `day`.
    fn starts_on(self, day: Date) -> bool {
        match self {
            BucketSize::Day => true,
            BucketSize::Week => day.weekday() == Weekday::Monday,
            BucketSize::Month => day.day() == 1,
        }
    }

    /// The last day of the one that `day` is in.
    fn last_day(self, day: Date) -> Date {
        let left = match self {
            BucketSize::Day => 0,
            BucketSize::Week => 6 - day.weekday().number_days_from_monday(),
            BucketSize::Month => day.month().length(day.year()) - day.day(),
        };
        day.saturating_add(time::Duration::days(i64::from(left)))
    }
}

/// A day, a week or a month of the period: its first and its last day, both included, of those
/// that are in the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsBucket)]
pub struct Bucket {
    #[serde(flatten)]
    days: Period,
    /// Whether all the days of the week or of the month are in the period: the first and the last
    /// can be cut by where it starts and ends, and then count less than the others for that.
    whole: bool,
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

/// The SQL condition that what is of the customer `$customer` is counted: `$1` is the customer access
/// and `$2` the customer of the [`Filters`], as [`counting`] binds them. Expands to a literal, to put
/// into `concat!`.
macro_rules! customer_counts {
    ($customer:literal) => {
        concat!(
            "($1::uuid[] IS NULL OR ",
            $customer,
            " = ANY($1)) AND ($2::uuid IS NULL OR ",
            $customer,
            " = $2)"
        )
    };
}

/// The SQL condition that the ticket `t` has the priority, the origin and the topic of the
/// [`Filters`], bound by [`counting`] as `$3`, `$4` and `$5`: with none of the three it holds also
/// where there is no ticket, and with one it does not. Expands to a literal, to put into `concat!`.
macro_rules! ticket_is_filtered {
    () => {
        concat!(
            "($3::text IS NULL OR t.priority = $3)
             AND ($4::text IS NULL OR t.origin = $4)
             AND ",
            topic_or_under!("t.topic_id", "$5")
        )
    };
}

/// The SQL condition that the ticket `t` is among those counted, as [`counting`] binds the customer
/// access and the [`Filters`]. Expands to a literal, to put into `concat!`.
macro_rules! ticket_counts {
    () => {
        concat!(
            customer_counts!("t.customer_id"),
            " AND ",
            ticket_is_filtered!()
        )
    };
}

/// The SQL of the bucket of a [`Span`] that an instant from `$6` on is in, with the span's instants
/// bound as `$6`, `$7` and `$8`: 0 for the period before, then 1 for the first bucket and so on.
/// Expands to a literal, to put into `concat!`.
macro_rules! bucket_of {
    ($instant:literal) => {
        concat!("width_bucket(", $instant, ", $7::timestamptz[])")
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
    /// day from which the figures are complete, or for deadlines before the help desk had an SLA.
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
    /// ticket counted here was opened before the core kept them, and always for the deadlines, the
    /// proposals and the remote sessions, of which there is none that the core did not keep.
    #[schema(format = Date)]
    complete_from: Option<String>,
}

/// A period to count in and the one before it: as the instants that a query binds, and as the
/// answer says them.
///
/// Each goes from the first instant of a day to that of the day after its last, so that the two
/// have nothing between them and share nothing; so do the buckets of the period.
struct Span {
    /// Where the period before starts.
    before_from: OffsetDateTime,
    /// Where each bucket of the period starts, in order: the first where the period does, and the
    /// period before ends.
    starts: Vec<OffsetDateTime>,
    /// Where the period ends, which is no instant of its own.
    end: OffsetDateTime,
    bucket_size: BucketSize,
    /// One for each of `starts`.
    buckets: Vec<Bucket>,
    covered: Covered,
}

/// What the figures of a tab are counted from, which says from which day they are complete.
enum CountedFrom<'a> {
    /// The changes of state, of the tickets that the customer access and the filters leave.
    ChangesOfState(&'a CustomerAccess, Filters),
    /// What the core kept each of since the first there was: the deadlines, or the proposals and the
    /// remote sessions.
    AlwaysKept,
}

impl Span {
    /// The span of the period `asked` for at `now`, for figures counted from `from`.
    async fn asked(
        db: &PgPool,
        asked: Asked,
        from: CountedFrom<'_>,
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
        let complete_from = match from {
            CountedFrom::ChangesOfState(access, filters) => {
                complete_from(db, &zone, before.from, access, filters).await?
            }
            CountedFrom::AlwaysKept => None,
        };
        let bucket_size = days.bucket_size();
        let mut starts = Vec::new();
        let mut buckets = Vec::new();
        for (bucket, whole) in days.buckets(bucket_size) {
            starts.push(zone.start_of(bucket.from)?);
            buckets.push(Bucket {
                days: bucket.period(),
                whole,
            });
        }
        Ok(Span {
            before_from: zone.start_of(before.from)?,
            end: zone.start_of(after)?,
            starts,
            bucket_size,
            buckets,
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
    /// The same tickets by when, over the period.
    over_time: TicketsOverTime,
}

/// The tickets opened and the tickets resolved over the period, day by day, week by week or month
/// by month.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTicketsOverTime)]
pub struct TicketsOverTime {
    bucket_size: BucketSize,
    /// All those of the period in order, those with no ticket included.
    buckets: Vec<TicketsInBucket>,
}

/// The tickets counted in a day, a week or a month: over all of them, the figures of the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTicketsInBucket)]
pub struct TicketsInBucket {
    #[serde(flatten)]
    bucket: Bucket,
    opened: i64,
    resolved: i64,
}

pub async fn overview(
    db: &PgPool,
    access: &CustomerAccess,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<Overview> {
    let from = CountedFrom::ChangesOfState(access, filters);
    let span = Span::asked(db, asked, from, now).await?;
    let query = sqlx::query_as(concat!(
        // A solution stands while the ticket leaves Resolved for Closed only.
        "WITH opened AS (
             SELECT ",
        bucket_of!("t.created_at"),
        " AS bucket, count(*) AS tickets
             FROM tickets t
             WHERE t.created_at >= $6 AND t.created_at < $8 AND ",
        ticket_counts!(),
        " GROUP BY bucket
         ), resolved AS (
             SELECT ",
        bucket_of!("h.changed_at"),
        " AS bucket, count(*) AS tickets
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.new_state = 'resolved' AND h.changed_at >= $6 AND h.changed_at < $8
               AND NOT EXISTS (SELECT 1 FROM ticket_history later
                               WHERE later.ticket_id = h.ticket_id AND later.id > h.id
                                 AND later.new_state <> 'closed')
               AND ",
        ticket_counts!(),
        " GROUP BY bucket
         )
         SELECT bucket, coalesce(opened.tickets, 0), coalesce(resolved.tickets, 0)
         FROM opened FULL JOIN resolved USING (bucket)"
    ));
    let counted: Vec<(i32, i64, i64)> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(span.starts)
        .bind(span.end)
        .fetch_all(db)
        .await?;
    // The figures are the sums of what is told over time, so that the two cannot differ.
    let in_bucket = |bucket: usize| {
        counted
            .iter()
            .find(|(counted, ..)| usize::try_from(*counted) == Ok(bucket))
            .map_or((0, 0), |(_, opened, resolved)| (*opened, *resolved))
    };
    let (opened_before, resolved_before) = in_bucket(0);
    let buckets: Vec<TicketsInBucket> = (1..)
        .zip(span.buckets)
        .map(|(at, bucket)| {
            let (opened, resolved) = in_bucket(at);
            TicketsInBucket {
                bucket,
                opened,
                resolved,
            }
        })
        .collect();
    let opened = buckets.iter().map(|bucket| bucket.opened).sum();
    let resolved = buckets.iter().map(|bucket| bucket.resolved).sum();
    // The history is needed whole to compare what is counted from it.
    let compared = span.covered.complete_from.is_none();
    Ok(Overview {
        covered: span.covered,
        opened: Figure::new(opened, Some(opened_before)),
        resolved: Figure::new(resolved, compared.then_some(resolved_before)),
        over_time: TicketsOverTime {
            bucket_size: span.bucket_size,
            buckets,
        },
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

/// The second tab of the statistics: whether the help desk keeps the times of its SLAs.
///
/// A deadline counts where it ended, as met or as missed; one past its due instant that has not ended
/// counts as missed today. One that ended as neither met nor missed is not counted, nor one still
/// running or stopped. Every deadline counts, also when a ticket has several of a kind, under the
/// customer, the topic and the priority its ticket has now.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSla)]
pub struct SlaFigures {
    #[serde(flatten)]
    covered: Covered,
    /// The default SLA as it reads now; null while the help desk has no SLA, when there is no
    /// deadline to count.
    default_sla: Option<DefaultSla>,
    /// The share of deadlines to respect, in hundredths, as it is now: the customer's own, if it has
    /// one, when the figures are filtered on a customer, else the installation's.
    to_respect_percent: i16,
    first_response: ShareFigure,
    solution: ShareFigure,
    /// The deadlines of both kinds met in the period. They are compared with the period before, as
    /// those missed are, only when the help desk had an SLA since it started: earlier no ticket could
    /// have a deadline, and that there were fewer would say nothing.
    met: Figure,
    /// The deadlines of both kinds missed in the period.
    missed: Figure,
    /// The same deadlines by when, over the period.
    over_time: SharesOverTime,
    /// By the priority the ticket has now, the most urgent first: every one, also with no deadline
    /// ended, or the one the figures are filtered on.
    by_priority: Vec<SharesOfPriority>,
    /// By the customer the ticket has now, those with a deadline that counts in the period: the one
    /// with the most missed first, then by name.
    by_customer: Vec<SharesOfCustomer>,
}

/// The default SLA, for the times it gives each priority.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsDefaultSla)]
pub struct DefaultSla {
    name: String,
    times: Times,
}

/// How many of the deadlines that ended were met.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsShare)]
pub struct Share {
    met: i64,
    /// The deadlines met and those missed.
    of: i64,
    /// The share met in whole hundredths, rounded down, so that it never reads as a share to respect
    /// that was not reached: 99 for 249 of 250. Null when no deadline ended.
    percent: Option<i64>,
    /// Whether the share met is at least the one to respect. Null when no deadline ended.
    respected: Option<bool>,
}

/// A share over the period, beside the same over the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsShareFigure)]
pub struct ShareFigure {
    #[serde(flatten)]
    share: Share,
    before: Share,
}

/// The shares of deadlines met over the period, day by day, week by week or month by month.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSharesOverTime)]
pub struct SharesOverTime {
    bucket_size: BucketSize,
    /// All those of the period in order, those in which no deadline ended included.
    buckets: Vec<SharesInBucket>,
}

/// The deadlines that ended in a day, a week or a month.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSharesInBucket)]
pub struct SharesInBucket {
    #[serde(flatten)]
    bucket: Bucket,
    first_response: Share,
    solution: Share,
}

/// The deadlines of the tickets of a priority.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSharesOfPriority)]
pub struct SharesOfPriority {
    priority: Priority,
    first_response: Share,
    solution: Share,
    /// Of both kinds.
    missed: i64,
}

/// The deadlines of the tickets of a customer.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSharesOfCustomer)]
pub struct SharesOfCustomer {
    id: Uuid,
    name: String,
    /// The name of the SLA chosen for the customer, retired or not; null when it goes by the default
    /// or has none.
    own_sla: Option<String>,
    /// The share to respect for this customer, in hundredths: its own, or the installation's.
    to_respect_percent: i16,
    first_response: Share,
    solution: Share,
    /// Of both kinds.
    missed: i64,
}

/// The share `part` is of `of`, in whole hundredths, rounded down; none of nothing.
fn whole_percent(part: i64, of: i64) -> Option<i64> {
    (of > 0).then(|| part * 100 / of)
}

/// Deadlines of one kind that ended.
#[derive(Debug, Clone, Copy, Default)]
struct Ended {
    met: i64,
    missed: i64,
}

impl Ended {
    fn share(self, to_respect_percent: i16) -> Share {
        let of = self.met + self.missed;
        let percent = whole_percent(self.met, of);
        Share {
            met: self.met,
            of,
            percent,
            // The share to respect is a whole number of hundredths: a share rounded down reaches it
            // only if the share itself does.
            respected: percent.map(|percent| percent >= i64::from(to_respect_percent)),
        }
    }
}

/// Deadlines of both kinds that ended.
#[derive(Debug, Clone, Copy, Default)]
struct EndedOfBoth {
    first_response: Ended,
    solution: Ended,
}

impl EndedOfBoth {
    fn met(self) -> i64 {
        self.first_response.met + self.solution.met
    }

    fn missed(self) -> i64 {
        self.first_response.missed + self.solution.missed
    }
}

/// The deadlines of one kind that ended in one bucket, or in the period for one priority or one
/// customer: the one of the three that is said.
#[derive(Debug, sqlx::FromRow)]
struct EndedRow {
    bucket: Option<i32>,
    priority: Option<Priority>,
    customer_id: Option<Uuid>,
    kind: Kind,
    met: i64,
    missed: i64,
}

/// The deadlines ended in the rows `of` holds for.
fn ended(rows: &[EndedRow], of: impl Fn(&EndedRow) -> bool) -> EndedOfBoth {
    let of_kind = |kind: Kind| {
        let rows = rows.iter().filter(|row| row.kind == kind && of(row));
        rows.fold(Ended::default(), |sum, row| Ended {
            met: sum.met + row.met,
            missed: sum.missed + row.missed,
        })
    };
    EndedOfBoth {
        first_response: of_kind(Kind::FirstResponse),
        solution: of_kind(Kind::Solution),
    }
}

pub async fn sla(
    db: &PgPool,
    access: &CustomerAccess,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<SlaFigures> {
    let span = Span::asked(db, asked, CountedFrom::AlwaysKept, now).await?;
    let default_sla = slas::list(db).await?.into_iter().find(|sla| sla.is_default);
    let first_sla: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT min(created_at) FROM sla_versions")
            .fetch_one(db)
            .await?;
    let compared = first_sla.is_some_and(|made| made <= span.before_from);
    // A customer outside the access has no share of its own, as one that does not exist.
    let to_respect_percent: i16 = sqlx::query_scalar(
        "SELECT coalesce(c.deadlines_to_respect_percent, s.deadlines_to_respect_percent)
         FROM installation_settings s
         LEFT JOIN customers c ON c.id = $2 AND ($1::uuid[] IS NULL OR c.id = ANY($1))",
    )
    .bind(access.narrowing())
    .bind(filters.customer)
    .fetch_one(db)
    .await?;
    let query = sqlx::query_as(concat!(
        // One not ended is missed after its due instant, that instant not included, as one ended is.
        "WITH deadlines AS (
             SELECT ",
        bucket_of!("coalesce(d.ended_at, $9)"),
        " AS bucket, t.priority, t.customer_id, d.kind,
                    coalesce(d.outcome, 'missed') = 'met' AS met
             FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
             WHERE (d.outcome IN ('met', 'missed') AND d.ended_at >= $6 AND d.ended_at < $8
                    OR d.ended_at IS NULL AND d.due_at < $9 AND $9 >= $6 AND $9 < $8)
               AND ",
        ticket_counts!(),
        ")
         SELECT bucket, NULL AS priority, NULL::uuid AS customer_id, kind,
                count(*) FILTER (WHERE met) AS met, count(*) FILTER (WHERE NOT met) AS missed
         FROM deadlines GROUP BY bucket, kind
         UNION ALL
         SELECT NULL, priority, NULL, kind,
                count(*) FILTER (WHERE met), count(*) FILTER (WHERE NOT met)
         FROM deadlines WHERE bucket > 0 GROUP BY priority, kind
         UNION ALL
         SELECT NULL, NULL, customer_id, kind,
                count(*) FILTER (WHERE met), count(*) FILTER (WHERE NOT met)
         FROM deadlines WHERE bucket > 0 GROUP BY customer_id, kind"
    ));
    let rows: Vec<EndedRow> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(span.starts)
        .bind(span.end)
        .bind(now)
        .fetch_all(db)
        .await?;

    let in_period = ended(&rows, |row| row.bucket.is_some_and(|bucket| bucket > 0));
    let before = ended(&rows, |row| row.bucket == Some(0));
    let share_figure = |now: Ended, before: Ended| ShareFigure {
        share: now.share(to_respect_percent),
        before: before.share(to_respect_percent),
    };
    let figure =
        |of: fn(EndedOfBoth) -> i64| Figure::new(of(in_period), compared.then(|| of(before)));
    let buckets = (1..)
        .zip(span.buckets)
        .map(|(at, bucket)| {
            let ended = ended(&rows, |row| row.bucket == Some(at));
            SharesInBucket {
                bucket,
                first_response: ended.first_response.share(to_respect_percent),
                solution: ended.solution.share(to_respect_percent),
            }
        })
        .collect();
    let by_priority = [
        Priority::Urgent,
        Priority::High,
        Priority::Normal,
        Priority::Low,
    ]
    .into_iter()
    .filter(|priority| filters.priority.is_none_or(|asked| asked == *priority))
    .map(|priority| {
        let ended = ended(&rows, |row| row.priority == Some(priority));
        SharesOfPriority {
            priority,
            first_response: ended.first_response.share(to_respect_percent),
            solution: ended.solution.share(to_respect_percent),
            missed: ended.missed(),
        }
    })
    .collect();
    Ok(SlaFigures {
        covered: span.covered,
        default_sla: default_sla.map(|sla| DefaultSla {
            name: sla.name,
            times: sla.version.content.times,
        }),
        to_respect_percent,
        first_response: share_figure(in_period.first_response, before.first_response),
        solution: share_figure(in_period.solution, before.solution),
        met: figure(EndedOfBoth::met),
        missed: figure(EndedOfBoth::missed),
        over_time: SharesOverTime {
            bucket_size: span.bucket_size,
            buckets,
        },
        by_priority,
        by_customer: shares_of_customers(db, &rows).await?,
    })
}

/// The customers that `rows` counts deadlines of, the one with the most missed first, then by name.
async fn shares_of_customers(db: &PgPool, rows: &[EndedRow]) -> Result<Vec<SharesOfCustomer>> {
    let mut of_customers: HashMap<Uuid, EndedOfBoth> = HashMap::new();
    for row in rows {
        if let Some(customer) = row.customer_id {
            let ended = of_customers.entry(customer).or_default();
            let of_kind = match row.kind {
                Kind::FirstResponse => &mut ended.first_response,
                Kind::Solution => &mut ended.solution,
            };
            (of_kind.met, of_kind.missed) = (row.met, row.missed);
        }
    }
    let ids: Vec<Uuid> = of_customers.keys().copied().collect();
    let customers: Vec<(Uuid, String, Option<String>, i16)> = sqlx::query_as(
        "SELECT c.id, c.name, own.name,
                coalesce(c.deadlines_to_respect_percent, s.deadlines_to_respect_percent)
         FROM customers c CROSS JOIN installation_settings s
         LEFT JOIN slas own ON own.id = c.sla_id
         WHERE c.id = ANY($1)
         ORDER BY lower(c.name), c.id",
    )
    .bind(ids)
    .fetch_all(db)
    .await?;
    let mut shares: Vec<SharesOfCustomer> = customers
        .into_iter()
        .map(|(id, name, own_sla, to_respect_percent)| {
            let ended = of_customers.get(&id).copied().unwrap_or_default();
            SharesOfCustomer {
                id,
                name,
                own_sla,
                to_respect_percent,
                first_response: ended.first_response.share(to_respect_percent),
                solution: ended.solution.share(to_respect_percent),
                missed: ended.missed(),
            }
        })
        .collect();
    shares.sort_by_key(|customer| Reverse(customer.missed));
    Ok(shares)
}

/// The last tab of the statistics: how the help desk works as a whole. It names no agent and has no
/// figure of one (ADR 0021).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTeam)]
pub struct TeamFigures {
    #[serde(flatten)]
    covered: Covered,
    open_now: OpenNow,
    /// The add-ons' proposals on inbox messages and on tickets that an agent accepted or discarded
    /// in the period, by when they did. One replaced by a newer one, or closed as the ticket was
    /// given a topic by hand, was decided by nobody and is not counted, nor is one still open.
    proposals: ProposalsFigure,
    /// The same proposals by kind: every kind, also with none decided.
    proposals_by_kind: Vec<ProposalsOfKind>,
    /// The remote sessions opened in the period, on the assets of the customers counted. A refused
    /// attempt is none.
    remote_sessions: Figure,
    /// The same remote sessions by view: every view, also with none opened.
    remote_sessions_by_view: Vec<RemoteSessionsOfView>,
}

/// The tickets open or waiting when the figures are read, whatever the period: they are compared
/// with nothing.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = StatisticsOpenNow)]
pub struct OpenNow {
    tickets: i64,
    /// Those that wait for the help desk, which are the open ones, as on the bench.
    waiting_for_help_desk: i64,
    /// Those with no assignee.
    unassigned: i64,
}

/// How many of the proposals decided were accepted.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsProposals)]
pub struct Decided {
    accepted: i64,
    /// The proposals accepted and those discarded.
    of: i64,
    /// The share accepted in whole hundredths, rounded down. Null when none was decided.
    percent: Option<i64>,
}

impl Decided {
    fn new(accepted: i64, of: i64) -> Decided {
        Decided {
            accepted,
            of,
            percent: whole_percent(accepted, of),
        }
    }
}

/// The proposals of a kind decided in the period, or in the one before.
#[derive(sqlx::FromRow)]
struct DecidedRow {
    kind: proposals::Kind,
    in_period: bool,
    accepted: i64,
    of: i64,
}

/// The proposals decided in the period, beside those decided in the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsProposalsFigure)]
pub struct ProposalsFigure {
    #[serde(flatten)]
    decided: Decided,
    before: Decided,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsProposalsOfKind)]
pub struct ProposalsOfKind {
    kind: proposals::Kind,
    #[serde(flatten)]
    decided: Decided,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsRemoteSessionsOfView)]
pub struct RemoteSessionsOfView {
    view: View,
    opened: i64,
}

pub async fn team(
    db: &PgPool,
    access: &CustomerAccess,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<TeamFigures> {
    let span = Span::asked(db, asked, CountedFrom::AlwaysKept, now).await?;
    let query = sqlx::query_as(concat!(
        "SELECT count(*) AS tickets,
                count(*) FILTER (WHERE t.state = 'open') AS waiting_for_help_desk,
                count(*) FILTER (WHERE t.assignee_id IS NULL) AS unassigned
         FROM tickets t
         WHERE t.state IN ('open', 'waiting') AND ",
        ticket_counts!(),
    ));
    let open_now: OpenNow = counting!(query, access, filters).fetch_one(db).await?;

    // One on an inbox message counts with the ticket the message is on now; while it is on none,
    // with the customer it is attributed to, which is whom agents see it by in the inbox. On a
    // parent a limited agent is not shown every message, nor is a proposal on one counted for them.
    // A kind this version does not know is counted for nobody.
    let query = sqlx::query_as(concat!(
        "SELECT p.kind, ",
        bucket_of!("p.decided_at"),
        " > 0 AS in_period, count(*) FILTER (WHERE p.state = 'accepted') AS accepted,
                count(*) AS of
         FROM proposals p
         LEFT JOIN messages m ON m.id = p.message_id
         LEFT JOIN tickets t ON t.id = coalesce(p.ticket_id, m.ticket_id)
         CROSS JOIN LATERAL (
             SELECT CASE WHEN t.id IS NULL THEN ",
        attributed_customer!(),
        " ELSE t.customer_id END AS customer_id, ",
        ticket_is_parent!(),
        " AS on_parent
         ) counted
         WHERE p.state IN ('accepted', 'discarded')
           AND p.decided_at >= $6 AND p.decided_at < $8
           AND ",
        customer_counts!("counted.customer_id"),
        " AND ",
        ticket_is_filtered!(),
        " AND p.kind = ANY ($9)
           AND ($1::uuid[] IS NULL OR ",
        proposal_names_only_within!("$1"),
        " AND (m.id IS NULL OR t.id IS NULL OR ",
        message_shown!("$1", "counted.on_parent"),
        "))
         GROUP BY p.kind, in_period"
    ));
    let proposals: Vec<DecidedRow> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(&span.starts)
        .bind(span.end)
        .bind(proposals::Kind::ALL.map(proposals::Kind::as_str))
        .fetch_all(db)
        .await?;
    let decided = |kind: proposals::Kind, in_period: bool| {
        proposals
            .iter()
            .find(|row| row.kind == kind && row.in_period == in_period)
            .map_or((0, 0), |row| (row.accepted, row.of))
    };
    // The figure is the sum of what is told by kind, so that the two cannot differ.
    let of_every_kind = |in_period: bool| {
        let (accepted, of) = proposals::Kind::ALL
            .iter()
            .map(|kind| decided(*kind, in_period))
            .fold((0, 0), |sum, kind| (sum.0 + kind.0, sum.1 + kind.1));
        Decided::new(accepted, of)
    };

    // Of the asset's customer, as recorded. What its ticket is narrows it only where the agent may
    // read that ticket, which can have moved to a customer outside the access.
    let query = sqlx::query_as(concat!(
        "SELECT r.view, ",
        bucket_of!("r.started_at"),
        " > 0 AS in_period, count(*)
         FROM remote_sessions r
         LEFT JOIN tickets t ON t.id = r.ticket_id
                            AND ($1::uuid[] IS NULL OR t.customer_id = ANY($1))
         WHERE r.link_ends_at IS NOT NULL
           AND r.started_at >= $6 AND r.started_at < $8
           AND ",
        customer_counts!("r.customer_id"),
        " AND ",
        ticket_is_filtered!(),
        " GROUP BY r.view, in_period"
    ));
    let sessions: Vec<(View, bool, i64)> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(&span.starts)
        .bind(span.end)
        .fetch_all(db)
        .await?;
    let opened = |of: Option<View>, in_period: bool| {
        sessions
            .iter()
            .filter(|(view, when, _)| *when == in_period && of.is_none_or(|of| of == *view))
            .map(|(.., opened)| opened)
            .sum()
    };
    Ok(TeamFigures {
        covered: span.covered,
        open_now,
        proposals: ProposalsFigure {
            decided: of_every_kind(true),
            before: of_every_kind(false),
        },
        proposals_by_kind: proposals::Kind::ALL
            .into_iter()
            .map(|kind| {
                let (accepted, of) = decided(kind, true);
                ProposalsOfKind {
                    kind,
                    decided: Decided::new(accepted, of),
                }
            })
            .collect(),
        remote_sessions: Figure::new(opened(None, true), Some(opened(None, false))),
        remote_sessions_by_view: View::ALL
            .into_iter()
            .map(|view| RemoteSessionsOfView {
                view,
                opened: opened(Some(view), true),
            })
            .collect(),
    })
}
