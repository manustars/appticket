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
use sqlx::{PgConnection, PgExecutor, PgPool, Postgres, Transaction};
use time::{Date, Month, OffsetDateTime, Weekday};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::customer_access::CustomerAccess;
use crate::error::{Result, rule};
use crate::figures_per_agent::{self, FiguresPerAgent};
use crate::migrations;
use crate::parents::ticket_is_parent;
use crate::proposals::{self, proposal_names_only_within};
use crate::remote_access::View;
use crate::roles::Grant;
use crate::slas::{self, Day, Times, written_day};
use crate::ticket_deadlines::{self, Kind};
use crate::tickets::{Priority, TicketOrigin, message_shown};
use crate::topics::{TicketTopic, Topic, topic_or_under};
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
    /// The agent it is assigned to: [`begin_read`] refuses one whose figures the reader may not see.
    pub agent: Option<Uuid>,
}

/// Who reads the statistics: what they may see of them.
#[derive(Debug, Clone, Copy)]
pub struct Reader<'a> {
    pub agent: Uuid,
    pub grant: &'a Grant,
    pub access: &'a CustomerAccess,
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

/// The SQL condition that the ticket `t` has the priority, the origin, the topic and the assignee of
/// the [`Filters`], bound by [`counting`] as `$3` to `$6`: with none of the four it holds also
/// where there is no ticket, and with one it does not. Expands to a literal, to put into `concat!`.
macro_rules! ticket_is_filtered {
    () => {
        concat!(
            "($3::text IS NULL OR t.priority = $3)
             AND ($4::text IS NULL OR t.origin = $4)
             AND ",
            topic_or_under!("t.topic_id", "$5"),
            " AND ($6::uuid IS NULL OR t.assignee_id = $6)"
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

/// The SQL of how many of the instants bound as `$8`, in order, are not after the one given. Of where
/// the buckets of a [`Span`] start, that is the bucket the instant is in, from 1, and 0 for the
/// period before; of where they end, the last bucket that was over by then. Expands to a literal, to
/// put into `concat!`.
macro_rules! bucket_of {
    ($instant:literal) => {
        concat!("width_bucket(", $instant, ", $8::timestamptz[])")
    };
}

/// The SQL condition that `$state` is one of a ticket still open: open, or waiting. Expands to a
/// literal, to put into `concat!`.
macro_rules! still_open {
    ($state:literal) => {
        concat!($state, " IN ('open', 'waiting')")
    };
}
pub(crate) use still_open;

/// A query with the parameters of `ticket_counts!` bound; its own start at `$7`.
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
            .bind($filters.agent)
            .persistent(false)
    };
}

/// The SQL condition that the row `h` of the history is its ticket's last solution, and that it
/// stands: the ticket left Resolved for Closed only, if at all. Expands to a literal, to put into
/// `concat!`.
macro_rules! solution_stands {
    () => {
        "h.new_state = 'resolved'
         AND NOT EXISTS (SELECT 1 FROM ticket_history later
                         WHERE later.ticket_id = h.ticket_id AND later.id > h.id
                           AND later.new_state <> 'closed')"
    };
}

/// The SQL condition that the deadline `d` counts from the instant `$from` to `$to`, `$now` being the
/// present: ended as met or missed then, or past its due instant and not ended, when now is then. One not
/// ended is missed after its due instant, that instant not included, as one ended is. Expands to a
/// literal, to put into `concat!`.
macro_rules! deadline_counts {
    ($from:literal, $to:literal, $now:literal) => {
        concat!(
            "(d.outcome IN ('met', 'missed') AND d.ended_at >= ",
            $from,
            " AND d.ended_at < ",
            $to,
            " OR d.ended_at IS NULL AND d.due_at < ",
            $now,
            " AND ",
            $now,
            " >= ",
            $from,
            " AND ",
            $now,
            " < ",
            $to,
            ")"
        )
    };
}

// After the macros above, which they use too.
mod agents;
mod changed_tickets;
mod customers;
mod deadlines;
mod export;
mod sorted_messages;
mod times;
mod what_if;

use agents::LoadByAgent;
pub use agents::{Agent, agents_to_filter_on};
pub use changed_tickets::ChangedTickets;
pub use customers::{CustomersFigures, customers};
pub use deadlines::{DeadlinesNow, MissedDeadline};
pub use export::{Language, Making, tickets_file, took_too_long};
pub use sorted_messages::SortedFigure;
pub use times::{Hours, TimesFigures, times};
use times::{HoursCounted, Taken, TimeFigure};
pub use what_if::{GivenUp, Limited, WhatIf, what_if};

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
    /// proposals and the remote sessions, of which there is none that the core did not keep: a figure
    /// beside those that is not complete says so itself.
    #[schema(format = Date)]
    complete_from: Option<String>,
    /// Whether the figures that single out an agent are on as these are read, and since when, which
    /// the page says to every agent.
    figures_per_agent: FiguresPerAgent,
    /// Whether these filters let times and deadlines be told, the inbox time limit included, on the tabs
    /// that have them: not while the figures are filtered on an agent, whoever reads them. Every figure
    /// of theirs is then null, which is neither none nor that the help desk has no SLA.
    times_told: bool,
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
    /// The first instant of the day the figures are complete from, when `covered` says one.
    complete_from: Option<OffsetDateTime>,
    zone: TimeZone,
    covered: Covered,
}

/// What the figures of a tab are counted from, which says from which day they are complete.
enum CountedFrom<'a> {
    /// The changes of state, of the tickets that the customer access and the filters leave.
    ChangesOfState(&'a CustomerAccess, Filters),
    /// What the core kept each of since the first there was: the deadlines, or the proposals and the
    /// remote sessions. The figures beside those that count changes in the tickets' history say for
    /// themselves from which day they are complete.
    AlwaysKept,
}

impl Span {
    /// The span of the period `asked` for at `now`, for figures counted from `from`.
    async fn asked(
        db: &mut PgConnection,
        asked: Asked,
        from: CountedFrom<'_>,
        figures_per_agent: FiguresPerAgent,
        times_told: bool,
        now: OffsetDateTime,
    ) -> Result<Span> {
        let zone = slas::installation_time_zone(&mut *db).await?;
        let days = Days::asked(asked, zone.day_at(now)?)?;
        let Some(before) = days.before() else {
            return rule("a period has a period of the same length before it");
        };
        let Some(after) = days.to.next_day() else {
            return rule("a period ends on a day that has another after it");
        };
        let complete_from = match from {
            CountedFrom::ChangesOfState(access, filters) => {
                let since = migrations::state_changes_kept_since(&mut *db).await?;
                complete_from(db, &zone, before.from, access, filters, since).await?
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
            complete_from: complete_from.map(|day| zone.start_of(day)).transpose()?,
            zone,
            covered: Covered {
                period: days.period(),
                period_before: before.period(),
                complete_from: complete_from.map(written_day),
                figures_per_agent,
                times_told,
            },
        })
    }
}

/// What every read of a tab starts with: the transaction of [`one_moment`] that its figures are read
/// in, and the span of the period `asked` for. Whether figures per agent are on is read in it too, so
/// that no figure of one is told once they are off, and a filter by agent that `reader` may not use is
/// refused here for every tab. Here too it is decided whether times and deadlines are told: never of
/// one agent, the reader included.
async fn begin_read(
    db: &PgPool,
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    from: CountedFrom<'_>,
    now: OffsetDateTime,
) -> Result<(Transaction<'static, Postgres>, Span)> {
    let mut tx = one_moment(db).await?;
    let figures_per_agent = figures_per_agent::state(&mut *tx).await?;
    agents::may_filter_on(reader, filters.agent, figures_per_agent)?;
    let times_told = filters.agent.is_none();
    let span = Span::asked(&mut tx, asked, from, figures_per_agent, times_told, now).await?;
    Ok((tx, span))
}

/// The first tab of the statistics: how many tickets come in and how many are solved, how many are
/// left open, and what comes in: when, from where and with which priority.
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
    /// The hours that the two times below are counted in. Null, as they are, while `times_told` is
    /// false.
    hours: Option<HoursCounted>,
    /// How long the first response took and how long the solution did, as on the Times tab.
    first_response: Option<TimeFigure>,
    solution: Option<TimeFigure>,
    /// The tickets opened and resolved by when, over the period, and how many were left open.
    over_time: TicketsOverTime,
    /// The tickets open or waiting when the figures are read, whatever the period.
    open_now: OpenNow,
    /// Those of them with a deadline at risk, or missed and not ended yet. Null while the help desk
    /// has no SLA, when no ticket can have a deadline, and while `times_told` is false.
    at_risk_now: Option<i64>,
    /// The tickets open now by how many days ago they were opened, the newest first: every band,
    /// also with no ticket.
    open_by_age: Vec<OpenOfAge>,
    /// The tickets opened in the period by when in the week, from Monday to Sunday.
    arrivals: Vec<ArrivalsOnDay>,
    /// The same tickets by where they come from: every origin, also with no ticket, or the one the
    /// figures are filtered on.
    by_origin: Vec<OpenedFrom>,
    /// The same tickets by the priority they have now, the most urgent first: every one, also with no
    /// ticket, or the one the figures are filtered on.
    by_priority: Vec<OpenedWithPriority>,
}

/// Tickets open now, by how many days ago they were opened in the installation's time zone.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOpenOfAge)]
pub struct OpenOfAge {
    /// The fewest days ago: 0 for today.
    from_days: i64,
    /// The most days ago, included; null for the last band, which has no end.
    to_days: Option<i64>,
    tickets: i64,
}

/// The tickets opened on a day of the week, over all those of the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsArrivalsOnDay)]
pub struct ArrivalsOnDay {
    day: Day,
    /// By the hour the installation's clock read, one for each from 0 to 23. An hour the clock goes
    /// through twice, as when summer time ends, counts the tickets of both times.
    #[schema(min_items = 24, max_items = 24)]
    by_hour: Vec<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOpenedFrom)]
pub struct OpenedFrom {
    origin: TicketOrigin,
    tickets: i64,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsOpenedWithPriority)]
pub struct OpenedWithPriority {
    priority: Priority,
    tickets: i64,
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

/// The tickets counted in a day, a week or a month: those opened and those resolved are, over all
/// of them, the figures of the period.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTicketsInBucket)]
pub struct TicketsInBucket {
    #[serde(flatten)]
    bucket: Bucket,
    opened: i64,
    resolved: i64,
    /// The tickets that were open or waiting at the end of its last day, or are now while that is
    /// not over. Null while it has not started, and when it cannot be known, as it ended before the
    /// core kept the changes of a ticket's state and a ticket counted here is that old.
    open_at_end: Option<i64>,
}

/// The bands the tickets open now are told in, by how many days ago they were opened: the fewest and
/// the most of each. The last has no end.
const AGES: [(i64, Option<i64>); 5] = [
    (0, Some(0)),
    (1, Some(3)),
    (4, Some(7)),
    (8, Some(30)),
    (31, None),
];

/// The priorities as the figures by priority tell them, the most urgent first.
const PRIORITIES: [Priority; 4] = [
    Priority::Urgent,
    Priority::High,
    Priority::Normal,
    Priority::Low,
];

/// The origins as the figures by origin tell them.
const ORIGINS: [TicketOrigin; 4] = [
    TicketOrigin::Mail,
    TicketOrigin::Portal,
    TicketOrigin::Addon,
    TicketOrigin::Agent,
];

pub async fn overview(
    db: &PgPool,
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    hours: Hours,
    now: OffsetDateTime,
) -> Result<Overview> {
    let access = reader.access;
    let from = CountedFrom::ChangesOfState(access, filters);
    // All of one moment, so that no figure counts a ticket that another does not know yet; but for
    // the deadlines at risk, read right after, which may differ by what changed in between.
    let (mut tx, span) = begin_read(db, reader, asked, filters, from, now).await?;
    let today = span.zone.day_at(now)?;
    // From when the tickets of each band were opened, the oldest first; the last band has no such day.
    let ages_from = AGES
        .iter()
        .rev()
        .filter_map(|(_, to_days)| *to_days)
        .map(|days| {
            let day = today.saturating_sub(time::Duration::days(days));
            Ok(span.zone.start_of(day)?)
        })
        .collect::<Result<Vec<_>>>()?;
    let query = sqlx::query_as(concat!(
        "WITH opened AS (
             SELECT ",
        bucket_of!("t.created_at"),
        " AS bucket, count(*) AS tickets
             FROM tickets t
             WHERE t.created_at >= $7 AND t.created_at < $9 AND ",
        ticket_counts!(),
        " GROUP BY bucket
         ), resolved AS (
             SELECT ",
        bucket_of!("h.changed_at"),
        " AS bucket, count(*) AS tickets
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $7 AND h.changed_at < $9 AND ",
        solution_stands!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY bucket
         )
         SELECT bucket, coalesce(opened.tickets, 0), coalesce(resolved.tickets, 0)
         FROM opened FULL JOIN resolved USING (bucket)"
    ));
    let counted: Vec<(i32, i64, i64)> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(&span.starts)
        .bind(span.end)
        .fetch_all(&mut *tx)
        .await?;
    let open = open_now(&mut *tx, access, filters, &ages_from).await?;
    let open_at_end = open_at_ends(&mut *tx, access, filters, &span, open.total, now).await?;
    let arrived = Arrived::read(&mut *tx, access, filters, &span).await?;
    let (with_deadlines, times) = if span.covered.times_told {
        (
            open_with_deadlines(&mut tx, access, filters).await?,
            Some(Taken::read(&mut tx, access, filters, &span, hours).await?),
        )
    } else {
        (None, None)
    };
    tx.commit().await?;
    // The figures are the sums of what is told over time, so that the two cannot differ.
    let in_bucket = |bucket: usize| {
        counted
            .iter()
            .find(|(counted, ..)| usize::try_from(*counted) == Ok(bucket))
            .map_or((0, 0), |(_, opened, resolved)| (*opened, *resolved))
    };
    let (opened_before, resolved_before) = in_bucket(0);
    let buckets: Vec<TicketsInBucket> = (1..)
        .zip(span.buckets.into_iter().zip(open_at_end))
        .map(|(at, (bucket, open_at_end))| {
            let (opened, resolved) = in_bucket(at);
            TicketsInBucket {
                bucket,
                opened,
                resolved,
                open_at_end,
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
        first_response: times.as_ref().map(|times| times.first_response(compared)),
        solution: times.as_ref().map(|times| times.solution(compared)),
        hours: times.map(|times| times.hours),
        over_time: TicketsOverTime {
            bucket_size: span.bucket_size,
            buckets,
        },
        at_risk_now: match with_deadlines {
            Some(tickets) => {
                let at_risk = ticket_deadlines::at_risk_now(db, &tickets, now).await?;
                Some(i64::try_from(at_risk.len()).unwrap_or(i64::MAX))
            }
            None => None,
        },
        open_by_age: AGES
            .into_iter()
            .zip(open.by_opening.into_iter().rev())
            .map(|((from_days, to_days), tickets)| OpenOfAge {
                from_days,
                to_days,
                tickets,
            })
            .collect(),
        open_now: open.total,
        arrivals: arrived.by_day_and_hour(),
        by_origin: ORIGINS
            .into_iter()
            .filter(|origin| filters.origin.is_none_or(|asked| asked == *origin))
            .map(|origin| OpenedFrom {
                origin,
                tickets: arrived.of(|row| row.origin == Some(origin)),
            })
            .collect(),
        by_priority: PRIORITIES
            .into_iter()
            .filter(|priority| filters.priority.is_none_or(|asked| asked == *priority))
            .map(|priority| OpenedWithPriority {
                priority,
                tickets: arrived.of(|row| row.priority == Some(priority)),
            })
            .collect(),
    })
}

/// A transaction whose reads are all of one moment, and which joins without parallel hash tables:
/// over years of tickets one that the parallel workers share takes more shared memory than a container
/// gives the database unless told to, 64 MB, and the read would fail. Each worker can still make its own.
async fn one_moment(db: &PgPool) -> Result<Transaction<'static, Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL enable_parallel_hash = off")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The tickets open now, in all and by when they were opened.
struct OpenTickets {
    total: OpenNow,
    /// Those opened before the first of the instants asked for, then those from each on.
    by_opening: Vec<i64>,
}

/// Counts the tickets that are open or waiting, in all and by the instants `from`, in order, that
/// they were opened from. One count for every tab that says how many there are.
async fn open_now(
    db: impl PgExecutor<'_>,
    access: &CustomerAccess,
    filters: Filters,
    from: &[OffsetDateTime],
) -> Result<OpenTickets> {
    let query = sqlx::query_as(concat!(
        "SELECT width_bucket(t.created_at, $7::timestamptz[]), count(*),
                count(*) FILTER (WHERE t.state = 'open'),
                count(*) FILTER (WHERE t.assignee_id IS NULL)
         FROM tickets t
         WHERE ",
        still_open!("t.state"),
        " AND ",
        ticket_counts!(),
        " GROUP BY 1"
    ));
    let rows: Vec<(i32, i64, i64, i64)> = counting!(query, access, filters)
        .bind(from)
        .fetch_all(db)
        .await?;
    let sum = |of: fn(&(i32, i64, i64, i64)) -> i64| rows.iter().map(of).sum();
    Ok(OpenTickets {
        total: OpenNow {
            tickets: sum(|row| row.1),
            waiting_for_help_desk: sum(|row| row.2),
            unassigned: sum(|row| row.3),
        },
        by_opening: (0..=from.len())
            .map(|at| {
                let row = rows.iter().find(|row| usize::try_from(row.0) == Ok(at));
                row.map_or(0, |row| row.1)
            })
            .collect(),
    })
}

/// How many tickets were open or waiting at the end of each bucket of the period, or are at `now`
/// for the one that is not over; none for one that has not started, or that ended before the core
/// kept the changes of state.
///
/// Counted back from those there are now, by what was opened, resolved, closed and reopened since:
/// so only what came after the first bucket is read, and a ticket resolved before the core kept
/// that, which now is not open, is not taken for one that was open ever since.
async fn open_at_ends(
    db: impl PgExecutor<'_>,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    open: OpenNow,
    now: OffsetDateTime,
) -> Result<Vec<Option<i64>>> {
    let ends: Vec<OffsetDateTime> = span.starts[1..].iter().copied().chain([span.end]).collect();
    let query = sqlx::query_as(concat!(
        "SELECT bucket, sum(more)::bigint FROM (
             SELECT ",
        bucket_of!("t.created_at"),
        " AS bucket, count(*) AS more
             FROM tickets t
             WHERE t.created_at >= $7 AND ",
        ticket_counts!(),
        " GROUP BY 1
             UNION ALL
             SELECT ",
        bucket_of!("h.changed_at"),
        ", sum(CASE WHEN ",
        still_open!("h.new_state"),
        " THEN 1 ELSE -1 END)
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $7 AND (",
        still_open!("h.new_state"),
        ") <> (",
        still_open!("h.old_state"),
        ") AND ",
        ticket_counts!(),
        " GROUP BY 1
         ) changes GROUP BY bucket"
    ));
    let changes: Vec<(i32, i64)> = counting!(query, access, filters)
        .bind(ends[0])
        .bind(&ends)
        .fetch_all(db)
        .await?;
    Ok((1..)
        .zip(span.starts.iter().zip(&ends))
        .map(|(at, (start, end))| {
            let known = *start <= now && span.complete_from.is_none_or(|from| *end >= from);
            let since = changes.iter().filter(|(ended, _)| *ended >= at);
            known.then(|| open.tickets - since.map(|(_, more)| more).sum::<i64>())
        })
        .collect())
}

/// The tickets open now with a deadline that has not ended and is not stopped; none while the help desk
/// has no SLA.
async fn open_with_deadlines(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
) -> Result<Option<Vec<Uuid>>> {
    if !slas::any(&mut *db).await? {
        return Ok(None);
    }
    let query = sqlx::query_scalar(concat!(
        "SELECT t.id FROM tickets t
         WHERE ",
        ticket_deadlines::can_be_at_risk!(),
        " AND ",
        ticket_counts!()
    ));
    Ok(Some(counting!(query, access, filters).fetch_all(db).await?))
}

/// The tickets opened in the period, told three ways: by day of the week and hour, by origin and by
/// priority.
struct Arrived(Vec<ArrivedRow>);

/// The tickets opened in the period in an hour of a day of the week, from an origin or with a
/// priority: the one of the three that is said.
#[derive(sqlx::FromRow)]
struct ArrivedRow {
    /// From 1, Monday, to 7, Sunday.
    day: Option<i32>,
    /// From 0 to 23, with its day.
    hour: Option<i32>,
    origin: Option<TicketOrigin>,
    priority: Option<Priority>,
    tickets: i64,
}

impl Arrived {
    async fn read(
        db: impl PgExecutor<'_>,
        access: &CustomerAccess,
        filters: Filters,
        span: &Span,
    ) -> Result<Arrived> {
        let start = span.starts[0];
        // What the clock reads is worked out from the zone as the core knows it, not as the database
        // does, so that a ticket is on the same day here and in the buckets.
        let (since, ahead): (Vec<_>, Vec<_>) =
            span.zone.offsets(start, span.end)?.into_iter().unzip();
        let query = sqlx::query_as(concat!(
            "WITH opened AS (
                 SELECT t.origin, t.priority,
                        t.created_at AT TIME ZONE 'UTC' + interval '1 second'
                        * ($10::int[])[width_bucket(t.created_at, $9::timestamptz[])] AS clock
                 FROM tickets t
                 WHERE t.created_at >= $7 AND t.created_at < $8 AND ",
            ticket_counts!(),
            "), told AS (
                 SELECT origin, priority, extract(isodow FROM clock)::int AS day,
                        extract(hour FROM clock)::int AS hour
                 FROM opened
             )
             SELECT day, hour, origin, priority, count(*) AS tickets
             FROM told GROUP BY GROUPING SETS ((day, hour), (origin), (priority))"
        ));
        let rows = counting!(query, access, filters)
            .bind(start)
            .bind(span.end)
            .bind(since)
            .bind(ahead)
            .fetch_all(db)
            .await?;
        Ok(Arrived(rows))
    }

    /// The tickets of the rows `of` holds for.
    fn of(&self, of: impl Fn(&ArrivedRow) -> bool) -> i64 {
        let rows = self.0.iter().filter(|row| of(row));
        rows.map(|row| row.tickets).sum()
    }

    fn by_day_and_hour(&self) -> Vec<ArrivalsOnDay> {
        (1..)
            .zip(Day::ALL)
            .map(|(at, day)| ArrivalsOnDay {
                day,
                by_hour: (0..24)
                    .map(|hour| self.of(|row| row.day == Some(at) && row.hour == Some(hour)))
                    .collect(),
            })
            .collect()
    }
}

/// The first whole day on which the core kept every change of one kind, kept `since` that instant, when
/// it comes after `first`, the first day counted; none when no ticket counted here is older than that,
/// so that nothing of theirs is missing.
async fn complete_from(
    db: &mut PgConnection,
    zone: &TimeZone,
    first: Date,
    access: &CustomerAccess,
    filters: Filters,
    since: Option<OffsetDateTime>,
) -> Result<Option<Date>> {
    let Some(since) = since else {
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
        "SELECT EXISTS (SELECT 1 FROM tickets t WHERE t.created_at < $7 AND ",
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
///
/// While `times_told` is false every figure of the deadlines and that of the inbox messages are null: the
/// figures told are the tickets whose priority changed and those reopened, beside the default SLA and the
/// share to respect, which are settings.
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
    first_response: Option<ShareFigure>,
    solution: Option<ShareFigure>,
    /// The deadlines of both kinds met in the period. They are compared with the period before, as
    /// those missed are, only when the help desk had an SLA since it started: earlier no ticket could
    /// have a deadline, and that there were fewer would say nothing.
    met: Option<Figure>,
    /// The deadlines of both kinds missed in the period.
    missed: Option<Figure>,
    /// The same deadlines by when, over the period.
    over_time: Option<SharesOverTime>,
    /// By the priority the ticket has now, the most urgent first: every one, also with no deadline
    /// ended, or the one the figures are filtered on.
    by_priority: Option<Vec<SharesOfPriority>>,
    /// By the customer the ticket has now, those with a deadline that counts in the period: the one
    /// with the most missed first, then by name.
    by_customer: Option<Vec<SharesOfCustomer>>,
    /// The tickets open now by their nearest deadline.
    now: Option<DeadlinesNow>,
    /// The deadlines that `missed` counts, one by one, the most late first: the first 100 of
    /// them.
    missed_deadlines: Option<Vec<MissedDeadline>>,
    /// The tickets whose priority changed in the period, whether or not they have a deadline: their
    /// times started again.
    priority_changed: ChangedTickets,
    /// The tickets that in the period went from resolved back to open, or to waiting.
    reopened: ChangedTickets,
    /// The inbox messages sorted in the period, by hand or by accepting a proposal, and how many of them
    /// within the inbox time limit: the limit there was as each was sorted. As a deadline does, one past
    /// the limit there is now that still waits counts today, as not sorted in time.
    inbox_sorted: Option<SortedFigure>,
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

/// The topics of `list` as the figures by topic tell them, in its order, a topic before those under it:
/// all, or with a topic `filtered` on that one and those under it, each with its id and those of all
/// the topics under it, whose tickets count under it too.
fn topics_told(list: Vec<Topic>, filtered: Option<Uuid>) -> Vec<(TicketTopic, Vec<Uuid>)> {
    /// Adds to `into` each of `topics` that `filtered` leaves, with itself and those under it.
    fn walk(
        topics: Vec<Topic>,
        filtered: Option<Uuid>,
        into: &mut Vec<(TicketTopic, Vec<Uuid>)>,
    ) -> Vec<Uuid> {
        let mut all = Vec::new();
        for topic in topics {
            let left = filtered.filter(|asked| *asked != topic.id);
            let place = into.len();
            let mut ids = walk(topic.children, left, into);
            ids.push(topic.id);
            if left.is_none() {
                let told = TicketTopic {
                    id: topic.id,
                    path: topic.path,
                    retired_at: topic.retired_at,
                };
                into.insert(place, (told, ids.clone()));
            }
            all.extend(ids);
        }
        all
    }
    let mut told = Vec::new();
    walk(list, filtered, &mut told);
    told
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
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<SlaFigures> {
    let access = reader.access;
    // All of one moment, so that the deadlines missed are listed as they are counted; but for where the
    // deadlines of the open tickets stand, read right after.
    let (mut tx, span) =
        begin_read(db, reader, asked, filters, CountedFrom::AlwaysKept, now).await?;
    let known_from = changed_tickets::changes_known_from(&mut tx, access, filters, &span).await?;
    let default_sla = slas::default_now(&mut tx).await?;
    let first_sla: Option<OffsetDateTime> =
        sqlx::query_scalar("SELECT min(created_at) FROM sla_versions")
            .fetch_one(&mut *tx)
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
    .fetch_one(&mut *tx)
    .await?;
    let times_told = span.covered.times_told;
    let rows = if times_told {
        ended_deadlines(&mut tx, access, filters, &span, now).await?
    } else {
        Vec::new()
    };
    let (by_customer, missed_deadlines, open, inbox_sorted) = if times_told {
        (
            Some(shares_of_customers(&mut *tx, &rows).await?),
            Some(deadlines::missed_in_period(&mut tx, access, filters, &span, now).await?),
            Some(deadlines::open_with_deadlines_first(&mut tx, access, filters).await?),
            Some(sorted_messages::sorted_messages(&mut tx, access, filters, &span, now).await?),
        )
    } else {
        (None, None, None, None)
    };
    let [priority_changed, reopened] =
        changed_tickets::changed_tickets(&mut tx, access, filters, &span, known_from).await?;
    tx.commit().await?;

    let in_period = ended(&rows, |row| row.bucket.is_some_and(|bucket| bucket > 0));
    let before = ended(&rows, |row| row.bucket == Some(0));
    let share_figure = |now: Ended, before: Ended| {
        times_told.then(|| ShareFigure {
            share: now.share(to_respect_percent),
            before: before.share(to_respect_percent),
        })
    };
    let figure = |of: fn(EndedOfBoth) -> i64| {
        times_told.then(|| Figure::new(of(in_period), compared.then(|| of(before))))
    };
    let over_time = times_told.then(|| SharesOverTime {
        bucket_size: span.bucket_size,
        buckets: (1..)
            .zip(span.buckets)
            .map(|(at, bucket)| {
                let ended = ended(&rows, |row| row.bucket == Some(at));
                SharesInBucket {
                    bucket,
                    first_response: ended.first_response.share(to_respect_percent),
                    solution: ended.solution.share(to_respect_percent),
                }
            })
            .collect(),
    });
    let by_priority = times_told.then(|| {
        PRIORITIES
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
            .collect()
    });
    Ok(SlaFigures {
        covered: span.covered,
        default_sla: default_sla.map(|(name, content)| DefaultSla {
            name,
            times: content.times,
        }),
        to_respect_percent,
        first_response: share_figure(in_period.first_response, before.first_response),
        solution: share_figure(in_period.solution, before.solution),
        met: figure(EndedOfBoth::met),
        missed: figure(EndedOfBoth::missed),
        over_time,
        by_priority,
        by_customer,
        now: match open {
            Some(open) => Some(DeadlinesNow::of(db, open, now).await?),
            None => None,
        },
        missed_deadlines,
        priority_changed,
        reopened,
        inbox_sorted,
    })
}

/// The deadlines that count in the period and in the one before it.
async fn ended_deadlines(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
    now: OffsetDateTime,
) -> Result<Vec<EndedRow>> {
    let query = sqlx::query_as(concat!(
        "WITH deadlines AS (
             SELECT ",
        bucket_of!("coalesce(d.ended_at, $10)"),
        " AS bucket, t.priority, t.customer_id, d.kind,
                    coalesce(d.outcome, 'missed') = 'met' AS met
             FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
             WHERE ",
        deadline_counts!("$7", "$9", "$10"),
        " AND ",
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
    Ok(counting!(query, access, filters)
        .bind(span.before_from)
        .bind(&span.starts)
        .bind(span.end)
        .bind(now)
        .fetch_all(db)
        .await?)
}

/// The customers that `rows` counts deadlines of, the one with the most missed first, then by name.
async fn shares_of_customers(
    db: impl PgExecutor<'_>,
    rows: &[EndedRow],
) -> Result<Vec<SharesOfCustomer>> {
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

/// The last tab of the statistics: how the help desk works as a whole and, only while figures per agent
/// are on, the tickets of each agent that the reading one may see (ADR 0021).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTeam)]
pub struct TeamFigures {
    #[serde(flatten)]
    covered: Covered,
    open_now: OpenNow,
    /// The tickets by the agent they are assigned to now. Null while figures per agent are off,
    /// whatever the role.
    by_agent: Option<LoadByAgent>,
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
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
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
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    now: OffsetDateTime,
) -> Result<TeamFigures> {
    let access = reader.access;
    // All of one moment, so that the tickets by agent are those that are open in all.
    let (mut tx, span) =
        begin_read(db, reader, asked, filters, CountedFrom::AlwaysKept, now).await?;
    let open_now = open_now(&mut *tx, access, filters, &[]).await?.total;
    let by_agent = agents::load_by_agent(&mut tx, reader, filters, &span).await?;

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
           AND p.decided_at >= $7 AND p.decided_at < $9
           AND ",
        customer_counts!("counted.customer_id"),
        " AND ",
        ticket_is_filtered!(),
        " AND p.kind = ANY ($10)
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
        .fetch_all(&mut *tx)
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
           AND r.started_at >= $7 AND r.started_at < $9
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
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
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
        by_agent,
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
