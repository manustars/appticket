//! How long tickets take (docs/domain-rules.md, "Statistics"): the wait for the first response and
//! the time to the solution, the latter split by where it went. What each ticket took is counted once,
//! by [`Taken`], for every figure that tells it on the Times tab and the Overview, and by
//! [`SolutionsByCustomer`] for the Customers and assets tab, which tells the solutions alone. The
//! tickets are read one after the other and only how long each took is kept, so that the core's memory
//! does not grow with their history.

use std::cmp::Reverse;
use std::collections::HashMap;

use futures_util::TryStreamExt;
use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use tokio::task::coop::consume_budget;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    Asked, CountedFrom, Covered, Filters, PRIORITIES, Reader, Span, begin_read, topics_told,
    whole_percent,
};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::migrations;
use crate::slas::{self, Content, Settings, Times};
use crate::tickets::{Priority, TicketState, is_a_reply};
// `ticket_counts!` expands to the last.
use crate::topics::{self, TicketTopic, Topic, topic_or_under};
use crate::waiting::WaitingReason;
use crate::working_time::{Calculator, Counting};

/// The hours that the times of the tickets are counted in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = StatisticsHoursChoice)]
pub enum Hours {
    /// Those each ticket's SLA counts its priority in, and those of the default SLA for a ticket
    /// without one.
    Sla,
    /// All of them.
    Clock,
}

/// How the times of the tickets are counted.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsHours)]
pub struct HoursCounted {
    /// The hours asked for; while the help desk has no SLA, the clock's.
    pub(super) counted: Hours,
    /// The default SLA as it reads now, also when the times are counted by the clock; null while the
    /// help desk has no SLA.
    default_sla: Option<DefaultHours>,
    /// What a day is worth in these times, in seconds: the hours of the longest day of the default
    /// SLA's coverage, whichever SLA a ticket has, and 24 hours by the clock. Null when that coverage
    /// has no hours on any day.
    day_seconds: Option<i64>,
}

/// The default SLA, for the hours it counts in.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsDefaultHours)]
pub struct DefaultHours {
    name: String,
    content: Content,
}

/// How long some tickets took.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTime)]
pub struct Time {
    /// The tickets it is of.
    tickets: i64,
    /// The one in the middle, or halfway between the two there; null without tickets.
    median_seconds: Option<i64>,
    /// The shortest that nine tickets in ten took no more than; null without tickets.
    nine_in_ten_seconds: Option<i64>,
    /// What a day is worth in this time, in seconds: as in `hours`, but 24 hours when every ticket it
    /// is of counts by the clock, as those of a priority their SLA counts at all hours do. Null when
    /// it is not to be told in days.
    day_seconds: Option<i64>,
}

/// The tickets whose time cannot be told, by why, so that they are in no figure of it.
#[derive(Debug, Default, Clone, Copy, Serialize, ToSchema)]
#[schema(as = StatisticsLeftOut)]
pub struct LeftOut {
    /// Opened before the core kept the changes of state.
    before_history: i64,
    /// Of an SLA whose coverage has no hours, or none the core can count.
    without_hours: i64,
}

/// How long the tickets of a period took.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimeOfPeriod)]
pub struct TimeOfPeriod {
    #[serde(flatten)]
    time: Time,
    /// The tickets that are of the period and not of this time.
    left_out: LeftOut,
}

/// How long the tickets of the period took, beside those of the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimeFigure)]
pub struct TimeFigure {
    #[serde(flatten)]
    time: TimeOfPeriod,
    /// Null when it cannot be known, as the period before starts before the day from which the
    /// figures are complete.
    before: Option<TimeOfPeriod>,
}

/// The Times tab of the statistics: how long tickets take.
///
/// A first response counts on the day of an agent's first reply, on a ticket from mail or from the
/// portal, whose requester awaits one; a solution on the day of the ticket's last, while it stands.
/// Both times count from the ticket's opening. The times of a ticket opened before the core kept the
/// changes of state are left out, and those of one whose hours cannot be counted, as in a coverage
/// with no hours: `left_out` says how many.
///
/// While `times_told` is false every time is null, and only the tickets resolved with a single reply are
/// told.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimes)]
pub struct TimesFigures {
    #[serde(flatten)]
    covered: Covered,
    hours: Option<HoursCounted>,
    first_response: Option<TimeFigure>,
    /// Without the time a ticket spent resolved before it was reopened.
    solution: Option<TimeFigure>,
    single_reply: SingleReplyFigure,
    /// The first responses of the period by how long they took: every band, also with no ticket.
    first_response_bands: Option<Vec<TicketsInBand>>,
    /// The solutions of the period, likewise.
    solution_bands: Option<Vec<TicketsInBand>>,
    /// Where the time to the solutions of the period went.
    time_spent: Option<TimeSpent>,
    /// By the priority the ticket has now, the most urgent first: every one, also with no ticket, or
    /// the one the figures are filtered on.
    by_priority: Option<Vec<TimesOfPriority>>,
    /// By the topic the ticket has now, those with a ticket: the one with the most solutions first.
    /// A ticket counts under its topic and under each above it, up to the one the figures are filtered
    /// on; those without a topic are last.
    by_topic: Option<Vec<TimesOfTopic>>,
}

/// How many of the tickets resolved that got a reply were resolved with that one alone.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSingleReply)]
pub struct SingleReply {
    tickets: i64,
    /// The tickets resolved with a reply or more.
    of: i64,
    /// The share of them in whole hundredths, rounded down. Null when there is none.
    percent: Option<i64>,
}

/// The same over the period, beside the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsSingleReplyFigure)]
pub struct SingleReplyFigure {
    #[serde(flatten)]
    single_reply: SingleReply,
    /// Null when it cannot be known, as the period before starts before the day from which the
    /// figures are complete.
    before: Option<SingleReply>,
}

/// The tickets that took from one time to another.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTicketsInBand)]
pub struct TicketsInBand {
    /// They took more than this, but for the first band, which starts at no time at all.
    from_seconds: i64,
    /// And this at most; null for the last band, which has no end.
    to_seconds: Option<i64>,
    tickets: i64,
}

/// The time to the solution of some tickets, all together, and where it went.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimeSpent)]
pub struct TimeSpent {
    /// The sum of `parts`.
    whole_seconds: i64,
    /// Every one, also with no time: worked on, then waiting by each reason.
    parts: Vec<PartOfTime>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsPartOfTime)]
pub struct PartOfTime {
    spent: Spent,
    seconds: i64,
    /// The share of the whole in hundredths, rounded down. Null when no time was spent at all.
    percent: Option<i64>,
}

/// Where a ticket's time goes: `worked_on` while it is open, or waiting for the `customer`, for a
/// supplier or another `third_party`, or for an `agreed_intervention`. A wait from before the core
/// asked for a reason was for the customer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = StatisticsSpent)]
pub enum Spent {
    WorkedOn,
    Customer,
    ThirdParty,
    AgreedIntervention,
}

impl Spent {
    const ALL: [Spent; 4] = [
        Spent::WorkedOn,
        Spent::Customer,
        Spent::ThirdParty,
        Spent::AgreedIntervention,
    ];

    /// Where the time goes from a change on, by the state it leads to and its waiting reason; no part
    /// of the time to the solution while the ticket is resolved.
    fn since(state: Option<TicketState>, reason: Option<WaitingReason>) -> Option<Spent> {
        match (reason, state) {
            (Some(WaitingReason::Customer), _) | (None, Some(TicketState::Waiting)) => {
                Some(Spent::Customer)
            }
            (Some(WaitingReason::ThirdParty), _) => Some(Spent::ThirdParty),
            (Some(WaitingReason::AgreedIntervention), _) => Some(Spent::AgreedIntervention),
            (None, Some(TicketState::Open)) => Some(Spent::WorkedOn),
            (None, Some(TicketState::Resolved | TicketState::Closed) | None) => None,
        }
    }
}

/// The times of the tickets of a priority.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimesOfPriority)]
pub struct TimesOfPriority {
    priority: Priority,
    first_response: Time,
    solution: Time,
}

/// The times of the tickets with a topic or one under it.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimesOfTopic)]
pub struct TimesOfTopic {
    /// Null for the tickets without one.
    topic: Option<TicketTopic>,
    first_response: Time,
    solution: Time,
}

/// The SQL condition that the row `h` of the history is the solution of the ticket `t`, in the period
/// that ends at `$8` or in the one before it, from `$7`, and of a ticket among those counted. Expands to
/// a literal, to put into `concat!`.
macro_rules! solutions {
    () => {
        concat!(
            "h.changed_at >= $7 AND h.changed_at < $8 AND ",
            solution_stands!(),
            " AND ",
            ticket_counts!()
        )
    };
}

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;

/// Where the bands of the wait for the first response end, but the last, which has no end.
const FIRST_RESPONSE_BANDS: [i64; 5] = [15 * MINUTE, 30 * MINUTE, HOUR, 4 * HOUR, 8 * HOUR];

/// Where those of the time to the solution do.
const SOLUTION_BANDS: [i64; 5] = [HOUR, 4 * HOUR, 8 * HOUR, 24 * HOUR, 72 * HOUR];

impl Time {
    /// Of these tickets, in `hours`.
    fn of<'a>(tickets: impl Iterator<Item = &'a Counted>, hours: &HoursCounted) -> Time {
        let mut by_the_clock = true;
        let mut times: Vec<Duration> = tickets
            .inspect(|ticket| by_the_clock &= ticket.by_the_clock)
            .map(|ticket| ticket.time)
            .collect();
        times.sort_unstable();
        let last = times.len().checked_sub(1);
        Time {
            tickets: count(times.len()),
            median_seconds: last
                .map(|last| (times[last / 2] + times[last.div_ceil(2)]) / 2)
                .map(Duration::whole_seconds),
            // As many tickets as make nine in ten, or just more, took no longer.
            nine_in_ten_seconds: last
                .map(|_| times[(times.len() * 9).div_ceil(10) - 1].whole_seconds()),
            day_seconds: match last {
                Some(_) if by_the_clock => Some(Duration::DAY.whole_seconds()),
                _ => hours.day_seconds,
            },
        }
    }
}

fn count(tickets: usize) -> i64 {
    i64::try_from(tickets).unwrap_or(i64::MAX)
}

/// How many of `counted` are in each band, of those that end at `ends` and the one after them.
fn in_bands<'a>(counted: impl Iterator<Item = &'a Counted>, ends: &[i64]) -> Vec<TicketsInBand> {
    let mut tickets = vec![0; ends.len() + 1];
    for Counted { time, .. } in counted {
        // One that ends with a band is still in it, as a deadline is met at its due instant.
        tickets[ends.partition_point(|end| Duration::seconds(*end) < *time)] += 1;
    }
    let from = [0].into_iter().chain(ends.iter().copied());
    let to = ends.iter().copied().map(Some).chain([None]);
    from.zip(to)
        .zip(tickets)
        .map(|((from_seconds, to_seconds), tickets)| TicketsInBand {
            from_seconds,
            to_seconds,
            tickets,
        })
        .collect()
}

/// How long a ticket's first response or its solution took, and what a figure counts it by: all that
/// is kept of a ticket.
struct Counted {
    /// In the period, or in the one before.
    in_period: bool,
    priority: Priority,
    topic: Option<Uuid>,
    /// Counted at all hours.
    by_the_clock: bool,
    time: Duration,
}

/// The first responses, or the solutions, of a period and of the one before it.
#[derive(Default)]
struct Ended {
    counted: Vec<Counted>,
    left_out: LeftOut,
    left_out_before: LeftOut,
}

impl Ended {
    /// Adds that of `ticket`, which took `time`, or could not be counted.
    fn add(&mut self, ticket: &TicketRow, time: Option<Duration>, counters: &Counters) {
        let left_out = if ticket.in_period {
            &mut self.left_out
        } else {
            &mut self.left_out_before
        };
        if ticket.before_history {
            left_out.before_history += 1;
        } else if let Some(time) = time {
            self.counted.push(Counted {
                in_period: ticket.in_period,
                priority: ticket.priority,
                topic: ticket.topic_id,
                by_the_clock: counters.by_the_clock(ticket),
                time,
            });
        } else {
            left_out.without_hours += 1;
        }
    }

    fn in_period(&self) -> impl Iterator<Item = &Counted> {
        self.counted.iter().filter(|ticket| ticket.in_period)
    }

    /// Of the period, beside the one before when it is `compared`.
    fn figure(&self, hours: &HoursCounted, compared: bool) -> TimeFigure {
        let before = self.counted.iter().filter(|ticket| !ticket.in_period);
        TimeFigure {
            time: TimeOfPeriod {
                time: Time::of(self.in_period(), hours),
                left_out: self.left_out,
            },
            before: compared.then(|| TimeOfPeriod {
                time: Time::of(before, hours),
                left_out: self.left_out_before,
            }),
        }
    }
}

/// The first responses and the solutions of a period and of the one before it, each with how long it
/// took: what every figure of the tickets' times is told from.
pub(super) struct Taken {
    pub(super) hours: HoursCounted,
    first_responses: Ended,
    solutions: Ended,
    /// Where the time of the solutions of the period went, for each of [`Spent::ALL`] in its order.
    spent: [Duration; 4],
}

/// What a ticket's times are counted by.
#[derive(sqlx::FromRow)]
pub(super) struct TicketRow {
    pub(super) id: Uuid,
    pub(super) in_period: bool,
    pub(super) before_history: bool,
    pub(super) customer_id: Uuid,
    pub(super) priority: Priority,
    pub(super) topic_id: Option<Uuid>,
    pub(super) version: Option<Uuid>,
    pub(super) created_at: OffsetDateTime,
    /// The instant of its first response, or of its solution.
    pub(super) at: OffsetDateTime,
}

/// A change of a ticket's state or waiting reason: when, and what it leads to.
pub(super) struct Change {
    pub(super) changed_at: OffsetDateTime,
    pub(super) new_state: Option<TicketState>,
    pub(super) new_waiting_reason: Option<WaitingReason>,
}

/// A ticket resolved, with one of the changes of its state or waiting reason before the solution, if
/// there is any.
#[derive(sqlx::FromRow)]
struct ChangeRow {
    #[sqlx(flatten)]
    ticket: TicketRow,
    changed_at: Option<OffsetDateTime>,
    new_state: Option<TicketState>,
    new_waiting_reason: Option<WaitingReason>,
}

impl Taken {
    /// Reads them in the caller's transaction, whose reads are of [`one_moment`].
    pub(super) async fn read(
        db: &mut PgConnection,
        access: &CustomerAccess,
        filters: Filters,
        span: &Span,
        hours: Hours,
    ) -> Result<Taken> {
        let kept_since = migrations::state_changes_kept_since(&mut *db).await?;
        let (hours, mut counters) = counting_in(db, hours, span.end).await?;
        // From the replies of the two periods, less those of a ticket with an earlier one, so that
        // what is read does not grow with the years before.
        let query = sqlx::query_as(concat!(
            "SELECT t.id, r.at >= $9 AS in_period, coalesce(t.created_at < $10, false) AS before_history,
                    t.customer_id, t.priority, t.topic_id, t.sla_version_id AS version, t.created_at, r.at
             FROM (
                 SELECT m.ticket_id, min(m.created_at) AS at FROM messages m
                 WHERE m.created_at >= $7 AND m.created_at < $8 AND ",
            is_a_reply!("m"),
            " GROUP BY m.ticket_id
             ) r JOIN tickets t ON t.id = r.ticket_id
             WHERE t.origin IN ('mail', 'portal')
               AND NOT EXISTS (SELECT 1 FROM messages e
                               WHERE e.ticket_id = r.ticket_id AND e.created_at < $7 AND ",
            is_a_reply!("e"),
            ") AND ",
            ticket_counts!()
        ));
        let mut rows = counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.end)
            .bind(span.starts[0])
            .bind(kept_since)
            .fetch(&mut *db);
        let mut first_responses = Ended::default();
        while let Some(ticket) = rows.try_next().await? {
            // Rows that are there already do not make the task wait: it lets others run every so many.
            consume_budget().await;
            let ticket: TicketRow = ticket;
            let wait = counters.wait(&ticket);
            first_responses.add(&ticket, wait, &counters);
        }
        drop(rows);
        let mut solutions = Ended::default();
        let mut spent = [Duration::ZERO; 4];
        let periods = [span.before_from, span.starts[0], span.end];
        let each = |ticket: &TicketRow, parts: Option<[Duration; 4]>, counters: &Counters| {
            if ticket.in_period && !ticket.before_history {
                for (sum, time) in spent.iter_mut().zip(parts.into_iter().flatten()) {
                    *sum = sum.saturating_add(time);
                }
            }
            solutions.add(ticket, whole(parts), counters);
        };
        each_solution(db, access, filters, periods, &mut counters, each).await?;
        Ok(Taken {
            hours,
            first_responses,
            solutions,
            spent,
        })
    }

    /// The wait for the first response, beside the period before when it is `compared`.
    pub(super) fn first_response(&self, compared: bool) -> TimeFigure {
        self.first_responses.figure(&self.hours, compared)
    }

    /// The time to the solution, likewise.
    pub(super) fn solution(&self, compared: bool) -> TimeFigure {
        self.solutions.figure(&self.hours, compared)
    }

    fn time_spent(&self) -> TimeSpent {
        let seconds = self.spent.map(Duration::whole_seconds);
        let whole_seconds = seconds.iter().sum();
        TimeSpent {
            whole_seconds,
            parts: Spent::ALL
                .into_iter()
                .zip(seconds)
                .map(|(spent, seconds)| PartOfTime {
                    spent,
                    seconds,
                    percent: whole_percent(seconds, whole_seconds),
                })
                .collect(),
        }
    }

    fn by_priority(&self, filtered: Option<Priority>) -> Vec<TimesOfPriority> {
        PRIORITIES
            .into_iter()
            .filter(|priority| filtered.is_none_or(|asked| asked == *priority))
            .map(|priority| {
                let of = |ended: &Ended| {
                    let tickets = ended.in_period().filter(|t| t.priority == priority);
                    Time::of(tickets, &self.hours)
                };
                TimesOfPriority {
                    priority,
                    first_response: of(&self.first_responses),
                    solution: of(&self.solutions),
                }
            })
            .collect()
    }

    fn by_topic(&self, list: Vec<Topic>, filtered: Option<Uuid>) -> Vec<TimesOfTopic> {
        let topics = topics_told(list, filtered);
        // The tickets are gone through once, however many topics there are.
        let by_own_topic = |ended: &'_ Ended| -> HashMap<Option<Uuid>, Vec<usize>> {
            let mut of_topics: HashMap<_, Vec<usize>> = HashMap::new();
            for (at, ticket) in ended.counted.iter().enumerate() {
                if ticket.in_period {
                    of_topics.entry(ticket.topic).or_default().push(at);
                }
            }
            of_topics
        };
        let waits = by_own_topic(&self.first_responses);
        let solved = by_own_topic(&self.solutions);
        let times = |topic: Option<TicketTopic>, ids: &[Option<Uuid>]| {
            let of_these = |ended: &Ended, of_topics: &HashMap<Option<Uuid>, Vec<usize>>| {
                let places = ids.iter().filter_map(|id| of_topics.get(id)).flatten();
                Time::of(places.map(|at| &ended.counted[*at]), &self.hours)
            };
            let times = TimesOfTopic {
                topic,
                first_response: of_these(&self.first_responses, &waits),
                solution: of_these(&self.solutions, &solved),
            };
            (times.first_response.tickets + times.solution.tickets > 0).then_some(times)
        };
        let mut told: Vec<TimesOfTopic> = topics
            .into_iter()
            .filter_map(|(topic, ids)| {
                let ids: Vec<_> = ids.into_iter().map(Some).collect();
                times(Some(topic), &ids)
            })
            .collect();
        // Those with as many stay in the order of the list, a topic before those under it.
        told.sort_by_key(|row| Reverse(row.solution.tickets));
        told.extend(times(None, &[None]));
        told
    }
}

/// Goes through the solutions of a period and of the one before it, and gives `each` its ticket with
/// where the time to it went, for each of [`Spent::ALL`]; none when that cannot be counted.
///
/// The three instants are where the period before starts, where the period does and where it ends: with
/// the first two the same there is no period before.
async fn each_solution(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    [before_from, from, end]: [OffsetDateTime; 3],
    counters: &mut Counters,
    mut each: impl FnMut(&TicketRow, Option<[Duration; 4]>, &Counters) + Send,
) -> Result<()> {
    let kept_since = migrations::state_changes_kept_since(&mut *db).await?;
    let query = sqlx::query_as(concat!(
        "SELECT s.*, e.changed_at, e.new_state, e.new_waiting_reason
         FROM (
             SELECT t.id, h.id AS solution, h.changed_at >= $9 AS in_period,
                    coalesce(t.created_at < $10, false) AS before_history, t.customer_id,
                    t.priority, t.topic_id, t.sla_version_id AS version, t.created_at,
                    h.changed_at AS at
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE ",
        solutions!(),
        ") s LEFT JOIN ticket_history e
             ON e.ticket_id = s.id AND e.id < s.solution AND NOT s.before_history
                AND (e.new_state IS NOT NULL OR e.new_waiting_reason IS NOT NULL)
         ORDER BY s.id, e.id"
    ));
    let mut rows = counting!(query, access, filters)
        .bind(before_from)
        .bind(end)
        .bind(from)
        .bind(kept_since)
        .fetch(&mut *db);
    let mut solved = |ticket: Solving, counters: &mut Counters| {
        let (ticket, parts) = ticket.solved(counters);
        each(&ticket, parts, counters);
    };
    let mut ticket: Option<Solving> = None;
    while let Some(row) = rows.try_next().await? {
        consume_budget().await;
        let row: ChangeRow = row;
        if ticket.as_ref().is_none_or(|t| t.ticket.id != row.ticket.id) {
            let next = Solving::opened(row.ticket, counters);
            if let Some(before) = ticket.replace(next) {
                solved(before, counters);
            }
        }
        if let (Some(ticket), Some(at)) = (&mut ticket, row.changed_at) {
            let next = Spent::since(row.new_state, row.new_waiting_reason);
            ticket.changes(at, next, counters);
        }
    }
    if let Some(last) = ticket {
        solved(last, counters);
    }
    Ok(())
}

/// The time to the solution of `ticket`, from where it went.
pub(super) struct ToSolution {
    pub(super) whole: Duration,
    /// Without what it waited, whatever for.
    pub(super) worked_on: Duration,
}

/// How long the solution of `ticket` took, counted as [`each_solution`] does, by the `changes` before
/// it in their order; none when that cannot be counted.
pub(super) fn to_solution(
    ticket: TicketRow,
    changes: &[Change],
    counters: &mut Counters,
) -> Option<ToSolution> {
    let mut solving = Solving::opened(ticket, counters);
    for change in changes {
        let next = Spent::since(change.new_state, change.new_waiting_reason);
        solving.changes(change.changed_at, next, counters);
    }
    let (_, parts) = solving.solved(counters);
    Some(ToSolution {
        whole: whole(parts)?,
        worked_on: parts?[Spent::WorkedOn as usize],
    })
}

/// The time to a solution, from where it went.
fn whole(parts: Option<[Duration; 4]>) -> Option<Duration> {
    parts.map(|parts| parts.into_iter().sum())
}

/// The solutions of a period, for each customer with one.
pub(super) struct SolutionsByCustomer {
    pub(super) hours: HoursCounted,
    of_customers: HashMap<Uuid, Ended>,
}

impl SolutionsByCustomer {
    /// Reads them in the caller's transaction, as [`Taken::read`].
    pub(super) async fn read(
        db: &mut PgConnection,
        access: &CustomerAccess,
        filters: Filters,
        span: &Span,
        hours: Hours,
    ) -> Result<SolutionsByCustomer> {
        let (hours, mut counters) = counting_in(db, hours, span.end).await?;
        let mut of_customers: HashMap<Uuid, Ended> = HashMap::new();
        let period_alone = [span.starts[0], span.starts[0], span.end];
        let each = |ticket: &TicketRow, parts, counters: &Counters| {
            let ended = of_customers.entry(ticket.customer_id).or_default();
            ended.add(ticket, whole(parts), counters);
        };
        each_solution(db, access, filters, period_alone, &mut counters, each).await?;
        Ok(SolutionsByCustomer {
            hours,
            of_customers,
        })
    }

    /// How long those of `customer` took; of no ticket for one without any.
    pub(super) fn of(&self, customer: Uuid) -> Time {
        let ended = self.of_customers.get(&customer);
        Time::of(ended.into_iter().flat_map(Ended::in_period), &self.hours)
    }

    /// Those of every customer that are in none of these times.
    pub(super) fn left_out(&self) -> LeftOut {
        let mut all = LeftOut::default();
        for Ended { left_out, .. } in self.of_customers.values() {
            all.before_history += left_out.before_history;
            all.without_hours += left_out.without_hours;
        }
        all
    }
}

/// A ticket whose changes are gone through in order, up to its solution.
struct Solving {
    ticket: TicketRow,
    /// Where its time goes since the last change, unless it is resolved.
    on: Option<Spent>,
    /// What [`Counters::left`] says of the last change; none when its time cannot be counted.
    left: Option<Duration>,
    /// For each of [`Spent::ALL`], in its order.
    spent: [Duration; 4],
}

impl Solving {
    fn opened(ticket: TicketRow, counters: &mut Counters) -> Solving {
        Solving {
            on: Some(Spent::WorkedOn),
            left: counters.left(&ticket, ticket.created_at),
            spent: [Duration::ZERO; 4],
            ticket,
        }
    }

    /// From `at` on its time goes to `next`.
    fn changes(&mut self, at: OffsetDateTime, next: Option<Spent>, counters: &mut Counters) {
        let left = counters.left(&self.ticket, at);
        if let (Some(on), Some(since), Some(left)) = (self.on, self.left, left) {
            let time = &mut self.spent[on as usize];
            *time = time.saturating_add((since - left).max(Duration::ZERO));
        }
        (self.on, self.left) = (next, self.left.and(left));
    }

    /// Where the time to its solution went.
    fn solved(mut self, counters: &mut Counters) -> (TicketRow, Option<[Duration; 4]>) {
        self.changes(self.ticket.at, None, counters);
        (self.ticket, self.left.map(|_| self.spent))
    }
}

/// How many of the tickets resolved in the period, and in the one before, were resolved with a
/// single reply, of those with one or more up to their solution.
async fn single_replies(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<[SingleReply; 2]> {
    let query = sqlx::query_as(concat!(
        "SELECT h.changed_at >= $9, count(*) FILTER (WHERE r.replies = 1), count(*)
         FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
         CROSS JOIN LATERAL (
             -- A reply to several key requesters is one, in a message each of the same instant.
             SELECT count(DISTINCT m.created_at) AS replies FROM messages m
             WHERE m.ticket_id = h.ticket_id AND m.created_at <= h.changed_at AND ",
        is_a_reply!("m"),
        ") r
         WHERE r.replies > 0 AND ",
        solutions!(),
        " GROUP BY 1"
    ));
    let rows: Vec<(bool, i64, i64)> = counting!(query, access, filters)
        .bind(span.before_from)
        .bind(span.end)
        .bind(span.starts[0])
        .fetch_all(db)
        .await?;
    Ok([true, false].map(|in_period| {
        let row = rows.iter().find(|row| row.0 == in_period);
        let (tickets, of) = row.map_or((0, 0), |row| (row.1, row.2));
        SingleReply {
            tickets,
            of,
            percent: whole_percent(tickets, of),
        }
    }))
}

/// What the times of the tickets are counted by, until an instant that none of theirs is after.
pub(super) struct Counters {
    end: OffsetDateTime,
    /// None by the clock.
    slas: Option<SlasHours>,
}

/// The hours of the SLAs: of each version, and of the default SLA.
struct SlasHours {
    versions: HashMap<Uuid, SlaHours>,
    default: SlaHours,
}

impl SlasHours {
    /// Those `ticket` counts in; none for a version not among them.
    fn of(&self, ticket: &TicketRow) -> Option<&SlaHours> {
        match ticket.version {
            Some(version) => self.versions.get(&version),
            None => Some(&self.default),
        }
    }
}

impl Counters {
    /// Whether the time of `ticket` is counted at all hours.
    fn by_the_clock(&self, ticket: &TicketRow) -> bool {
        self.slas.as_ref().is_none_or(|slas| {
            let sla = slas.of(ticket);
            sla.is_some_and(|sla| sla.times.of(ticket.priority).counting() == Counting::AtAllHours)
        })
    }

    /// The time of `ticket` from `at` until the end; none when it cannot be counted. What it is less
    /// at a later instant is the time between the two.
    fn left(&mut self, ticket: &TicketRow, at: OffsetDateTime) -> Option<Duration> {
        if self.by_the_clock(ticket) {
            return Some(self.end - at);
        }
        self.coverage_of(ticket.version)?.left(at)
    }

    /// The time of `ticket` from its opening to its instant: the wait for its first response, when that
    /// is the instant. None when it cannot be counted.
    pub(super) fn wait(&mut self, ticket: &TicketRow) -> Option<Duration> {
        let opened = self.left(ticket, ticket.created_at)?;
        let ended = self.left(ticket, ticket.at)?;
        Some((opened - ended).max(Duration::ZERO))
    }

    /// The coverage of the version of an SLA that a ticket took, of the default SLA for one without;
    /// none when no time can be counted in it.
    fn coverage_of(&mut self, version: Option<Uuid>) -> Option<&mut CoveredTime> {
        let slas = self.slas.as_mut()?;
        let sla = match version {
            Some(version) => slas.versions.get_mut(&version)?,
            None => &mut slas.default,
        };
        sla.coverage.as_mut()
    }

    /// The time between two instants, neither after the end, in the coverage of the `version` a ticket
    /// took; none when it cannot be counted.
    pub(super) fn between(
        &mut self,
        version: Option<Uuid>,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> Option<Duration> {
        let coverage = self.coverage_of(version)?;
        Some((coverage.left(from)? - coverage.left(to)?).max(Duration::ZERO))
    }
}

/// The hours an SLA counts in: at all of them for the priorities it says, else in its coverage, which
/// is none when no time can be counted in it.
struct SlaHours {
    times: Times,
    coverage: Option<CoveredTime>,
}

impl SlaHours {
    /// The hours `content` says, under the installation's `settings`, if it has any the core knows.
    fn new(content: &Content, settings: Option<&Settings>, end: OffsetDateTime) -> SlaHours {
        let calculator = settings.and_then(|settings| content.calculator(settings).ok());
        SlaHours {
            times: content.times,
            coverage: calculator
                // In a coverage without hours no time passes, which would read as none taken.
                .filter(|calculator| {
                    let day = calculator.coverage.working_day(Counting::InCoverage);
                    day.is_ok()
                })
                .map(|calculator| CoveredTime::until(end, calculator)),
        }
    }
}

/// The working time from any instant until one end. The whole weeks before it are added up once, as
/// they are asked for, so that a ticket open for years costs no more than one of a few days: the
/// calculator goes along the days one by one.
struct CoveredTime {
    calculator: Calculator,
    end: OffsetDateTime,
    /// The working time of the last weeks before `end`: of none, of one, of two and so on.
    weeks: Vec<Duration>,
}

impl CoveredTime {
    fn until(end: OffsetDateTime, calculator: Calculator) -> CoveredTime {
        CoveredTime {
            calculator,
            end,
            weeks: vec![Duration::ZERO],
        }
    }

    /// The working time from `at` until the end; none when it cannot be counted.
    fn left(&mut self, at: OffsetDateTime) -> Option<Duration> {
        let between = |from, to| {
            let time = self.calculator.between(Counting::InCoverage, from, to);
            time.ok()
        };
        let weeks = usize::try_from((self.end - at).whole_weeks()).unwrap_or(0);
        while self.weeks.len() <= weeks {
            let last = self.weeks[self.weeks.len() - 1];
            let to = self.end - Duration::WEEK * u32::try_from(self.weeks.len() - 1).ok()?;
            let from = to.checked_sub(Duration::WEEK)?;
            self.weeks.push(last + between(from, to)?);
        }
        let from_there = self.end - Duration::WEEK * u32::try_from(weeks).ok()?;
        Some(self.weeks[weeks] + between(at, from_there)?)
    }
}

/// How the times are counted in the hours asked for, until `end`, and what is said of it.
pub(super) async fn counting_in(
    db: &mut PgConnection,
    asked: Hours,
    end: OffsetDateTime,
) -> Result<(HoursCounted, Counters)> {
    let default_sla = slas::default_now(&mut *db)
        .await?
        .map(|(name, content)| DefaultHours { name, content });
    let default = match &default_sla {
        Some(default) if asked == Hours::Sla => &default.content,
        _ => {
            let hours = HoursCounted {
                counted: Hours::Clock,
                default_sla,
                day_seconds: Some(Duration::DAY.whole_seconds()),
            };
            return Ok((hours, Counters { end, slas: None }));
        }
    };
    let settings = slas::stored_settings(&mut *db).await?.ok();
    let hours_of = |content: &Content| SlaHours::new(content, settings.as_ref(), end);
    // Every version, before the tickets are gone through: a help desk has a few.
    let versions: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM sla_versions")
        .fetch_all(&mut *db)
        .await?;
    let versions = slas::contents(&mut *db, &versions).await?;
    let slas = SlasHours {
        versions: versions
            .into_iter()
            .map(|(version, content)| (version, hours_of(&content)))
            .collect(),
        default: hours_of(default),
    };
    // A coverage the core cannot read has no day, as its tickets have no time.
    let day = default.coverage().ok().and_then(|coverage| {
        let day = coverage.working_day(Counting::InCoverage).ok()?;
        Some(day.whole_seconds())
    });
    let hours = HoursCounted {
        counted: Hours::Sla,
        day_seconds: day,
        default_sla,
    };
    Ok((
        hours,
        Counters {
            end,
            slas: Some(slas),
        },
    ))
}

pub async fn times(
    db: &PgPool,
    reader: Reader<'_>,
    asked: Asked,
    filters: Filters,
    hours: Hours,
    now: OffsetDateTime,
) -> Result<TimesFigures> {
    let access = reader.access;
    let from = CountedFrom::ChangesOfState(access, filters);
    let (mut tx, span) = begin_read(db, reader, asked, filters, from, now).await?;
    let taken = if span.covered.times_told {
        Some(Taken::read(&mut tx, access, filters, &span, hours).await?)
    } else {
        None
    };
    let [single_reply, single_reply_before] =
        single_replies(&mut tx, access, filters, &span).await?;
    tx.commit().await?;
    let compared = span.covered.complete_from.is_none();
    Ok(TimesFigures {
        first_response: taken.as_ref().map(|taken| taken.first_response(compared)),
        solution: taken.as_ref().map(|taken| taken.solution(compared)),
        single_reply: SingleReplyFigure {
            single_reply,
            before: compared.then_some(single_reply_before),
        },
        first_response_bands: taken
            .as_ref()
            .map(|taken| in_bands(taken.first_responses.in_period(), &FIRST_RESPONSE_BANDS)),
        solution_bands: taken
            .as_ref()
            .map(|taken| in_bands(taken.solutions.in_period(), &SOLUTION_BANDS)),
        time_spent: taken.as_ref().map(Taken::time_spent),
        by_priority: taken
            .as_ref()
            .map(|taken| taken.by_priority(filters.priority)),
        by_topic: match &taken {
            Some(taken) => Some(taken.by_topic(topics::list(db).await?, filters.topic)),
            None => None,
        },
        covered: span.covered,
        hours: taken.map(|taken| taken.hours),
    })
}

#[cfg(test)]
mod tests {
    use time::macros::datetime;

    use super::*;
    use crate::working_time::{Country, Coverage, DayHours, TimeZone};

    /// What is left at an instant less what is left at a later one is what the calculator counts
    /// between the two, however many weeks they are from the end and across changes of the clock.
    #[test]
    fn the_time_left_is_the_calculator_s() {
        let hours = |opens, closes| DayHours::new(opens, closes).unwrap();
        let coverage = Coverage::new([
            (
                time::Weekday::Tuesday,
                hours(time::macros::time!(8:30), time::macros::time!(18:00)),
            ),
            // The hours of the night the clock changes in.
            (
                time::Weekday::Sunday,
                hours(time::Time::MIDNIGHT, time::Time::MIDNIGHT),
            ),
        ]);
        let calculator = Calculator {
            coverage: coverage.unwrap(),
            closed_days: Default::default(),
            national_holidays_closed: true,
            country: Country::Italy,
            time_zone: TimeZone::named("Europe/Rome").unwrap(),
        };
        let end = datetime!(2026-12-28 00:00 +1);
        let mut covered = CoveredTime::until(end, calculator.clone());
        let mut from = datetime!(2025-12-01 03:17 UTC);
        while from < end {
            for later in [Duration::hours(5), Duration::days(7), Duration::days(200)] {
                let to = (from + later).min(end);
                assert_eq!(
                    covered.left(from).unwrap() - covered.left(to).unwrap(),
                    calculator.between(Counting::InCoverage, from, to).unwrap(),
                    "{from} {to}"
                );
            }
            from += Duration::hours(37);
        }
    }
}
