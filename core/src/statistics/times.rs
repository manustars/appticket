//! How long tickets take (docs/domain-rules.md, "Statistics"): the wait for the first response and
//! the time to the solution, the latter split by where it went. What each ticket took is counted once,
//! by [`Taken`], for every figure that tells it: the Times tab and the Overview's.

use std::cmp::Reverse;
use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Asked, CountedFrom, Covered, Filters, PRIORITIES, Span, one_moment, whole_percent};
use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::migrations;
use crate::slas::{self, Content, Settings, Times};
use crate::ticket_deadlines::CountedBy;
use crate::tickets::{Priority, is_a_reply};
// `ticket_counts!` expands to the last.
use crate::topics::{self, TicketTopic, Topic, topic_or_under};
use crate::working_time::Counting;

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
    counted: Hours,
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
}

/// How long the tickets of the period took, beside those of the period before.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimeFigure)]
pub struct TimeFigure {
    #[serde(flatten)]
    time: Time,
    /// Null when it cannot be known, as the period before starts before the day from which the
    /// figures are complete.
    before: Option<Time>,
}

/// The Times tab of the statistics: how long tickets take.
///
/// A first response counts on the day of an agent's first reply, on a ticket from mail or from the
/// portal, whose requester awaits one; a solution on the day of the ticket's last, while it stands.
/// Both times count from the ticket's opening. A ticket opened before the core kept the changes of
/// state counts in none, nor one whose hours cannot be counted, as in a coverage with no hours.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsTimes)]
pub struct TimesFigures {
    #[serde(flatten)]
    covered: Covered,
    hours: HoursCounted,
    first_response: TimeFigure,
    /// Without the time a ticket spent resolved before it was reopened.
    solution: TimeFigure,
    single_reply: SingleReplyFigure,
    /// The first responses of the period by how long they took: every band, also with no ticket.
    first_response_bands: Vec<TicketsInBand>,
    /// The solutions of the period, likewise.
    solution_bands: Vec<TicketsInBand>,
    /// Where the time to the solutions of the period went.
    time_spent: TimeSpent,
    /// By the priority the ticket has now, the most urgent first: every one, also with no ticket, or
    /// the one the figures are filtered on.
    by_priority: Vec<TimesOfPriority>,
    /// By the topic the ticket has now, those with a ticket: the one with the most solutions first.
    /// A ticket counts under its topic and under each above it, up to the one the figures are filtered
    /// on; those without a topic are last.
    by_topic: Vec<TimesOfTopic>,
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
    /// Null when it cannot be known, as for the times.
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

    /// Where the time goes from a change on, by the waiting reason or else the state it leads to; no
    /// part of the time to the solution while the ticket is resolved.
    fn since(changed_to: &str) -> Option<Spent> {
        match changed_to {
            "open" => Some(Spent::WorkedOn),
            "waiting" | "customer" => Some(Spent::Customer),
            "third_party" => Some(Spent::ThirdParty),
            "agreed_intervention" => Some(Spent::AgreedIntervention),
            _ => None,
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
/// that ends at `$7` or in the one before it, from `$6`, of a ticket opened since the core keeps the
/// changes of state, which is bound as `$8`, and among those counted. Expands to a literal, to put into
/// `concat!`.
macro_rules! solutions {
    () => {
        concat!(
            "h.changed_at >= $6 AND h.changed_at < $7
             AND ($8::timestamptz IS NULL OR t.created_at >= $8) AND ",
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
    fn of(times: impl Iterator<Item = Duration>) -> Time {
        let mut times: Vec<Duration> = times.collect();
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
        }
    }
}

fn count(tickets: usize) -> i64 {
    i64::try_from(tickets).unwrap_or(i64::MAX)
}

/// How many of `times` are in each band, of those that end at `ends` and the one after them.
fn in_bands(times: impl Iterator<Item = Duration>, ends: &[i64]) -> Vec<TicketsInBand> {
    let mut tickets = vec![0; ends.len() + 1];
    for time in times {
        // One that ends with a band is still in it, as a deadline is met at its due instant.
        tickets[ends.partition_point(|end| Duration::seconds(*end) < time)] += 1;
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

/// A ticket's first response, and how long the requester waited for it.
struct FirstResponse {
    of: Of,
    wait: Duration,
}

/// A ticket's last solution, and how long it took.
struct Solution {
    of: Of,
    /// For each of [`Spent::ALL`], in its order.
    spent: [Duration; 4],
}

impl Solution {
    fn time(&self) -> Duration {
        self.spent.into_iter().sum()
    }
}

/// What a figure counts a ticket by.
#[derive(Clone, Copy)]
struct Of {
    /// In the period, or in the one before.
    in_period: bool,
    priority: Priority,
    topic: Option<Uuid>,
}

/// The first responses and the solutions of a period and of the one before it, each with how long it
/// took: what every figure of the tickets' times is told from.
pub(super) struct Taken {
    pub(super) hours: HoursCounted,
    first_responses: Vec<FirstResponse>,
    solutions: Vec<Solution>,
}

/// What a ticket's times are counted by.
#[derive(sqlx::FromRow)]
struct TicketRow {
    id: Uuid,
    in_period: bool,
    priority: Priority,
    topic_id: Option<Uuid>,
    version: Option<Uuid>,
    created_at: OffsetDateTime,
    /// The instant of its first response, or of its solution.
    at: OffsetDateTime,
}

impl TicketRow {
    fn of(&self) -> Of {
        Of {
            in_period: self.in_period,
            priority: self.priority,
            topic: self.topic_id,
        }
    }
}

/// A change of the state or of the waiting reason of a ticket before its solution.
#[derive(sqlx::FromRow)]
struct ChangeRow {
    ticket_id: Uuid,
    changed_at: OffsetDateTime,
    /// The waiting reason it led to, or else the state.
    changed_to: String,
}

impl Taken {
    /// Reads them in the caller's transaction, whose reads are of one moment, and which joins without
    /// parallel hash tables from here on.
    pub(super) async fn read(
        db: &mut PgConnection,
        access: &CustomerAccess,
        filters: Filters,
        span: &Span,
        hours: Hours,
    ) -> Result<Taken> {
        // Over years of tickets a hash table that the parallel workers share takes more shared memory
        // than a container gives the database unless told to, 64 MB, and the read would fail. Each
        // worker can still make its own.
        sqlx::query("SET LOCAL enable_parallel_hash = off")
            .execute(&mut *db)
            .await?;
        let kept_since = migrations::state_changes_kept_since(&mut *db).await?;
        let query = sqlx::query_as(concat!(
            "SELECT t.id, r.at >= $9 AS in_period, t.priority, t.topic_id, t.sla_version_id AS version,
                    t.created_at, r.at
             FROM tickets t JOIN (
                 SELECT m.ticket_id, min(m.created_at) AS at FROM messages m
                 WHERE ",
            is_a_reply!("m"),
            " GROUP BY m.ticket_id
             ) r ON r.ticket_id = t.id
             WHERE t.origin IN ('mail', 'portal') AND r.at >= $6 AND r.at < $7
               AND ($8::timestamptz IS NULL OR t.created_at >= $8)
               AND ",
            ticket_counts!()
        ));
        let first_responses: Vec<TicketRow> = counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.end)
            .bind(kept_since)
            .bind(span.starts[0])
            .fetch_all(&mut *db)
            .await?;
        let query = sqlx::query_as(concat!(
            "SELECT t.id, h.changed_at >= $9 AS in_period, t.priority, t.topic_id,
                    t.sla_version_id AS version, t.created_at, h.changed_at AS at
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE ",
            solutions!()
        ));
        let solutions: Vec<TicketRow> = counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.end)
            .bind(kept_since)
            .bind(span.starts[0])
            .fetch_all(&mut *db)
            .await?;
        // Apart from the solutions, as most tickets have none of them.
        let query = sqlx::query_as(concat!(
            "SELECT e.ticket_id, e.changed_at,
                    coalesce(e.new_waiting_reason, e.new_state) AS changed_to
             FROM ticket_history e JOIN (
                 SELECT h.ticket_id, h.id
                 FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
                 WHERE ",
            solutions!(),
            ") solution ON solution.ticket_id = e.ticket_id AND e.id < solution.id
             WHERE coalesce(e.new_waiting_reason, e.new_state) IS NOT NULL
             ORDER BY e.id"
        ));
        let changes: Vec<ChangeRow> = counting!(query, access, filters)
            .bind(span.before_from)
            .bind(span.end)
            .bind(kept_since)
            .fetch_all(&mut *db)
            .await?;
        let mut changes_of: HashMap<Uuid, Vec<ChangeRow>> = HashMap::new();
        for change in changes {
            changes_of.entry(change.ticket_id).or_default().push(change);
        }
        let versions = first_responses
            .iter()
            .chain(&solutions)
            .filter_map(|ticket| ticket.version)
            .collect();
        let (hours, counting) = counting_in(db, hours, versions).await?;
        Ok(Taken {
            hours,
            first_responses: first_responses
                .iter()
                .filter_map(|ticket| {
                    let by = counting.of(ticket)?;
                    Some(FirstResponse {
                        of: ticket.of(),
                        wait: by.between(ticket.created_at, ticket.at).ok()?,
                    })
                })
                .collect(),
            solutions: solutions
                .iter()
                .filter_map(|ticket| {
                    let changes = changes_of.get(&ticket.id).map_or(&[][..], Vec::as_slice);
                    Some(Solution {
                        of: ticket.of(),
                        spent: spent(ticket, changes, counting.of(ticket)?)?,
                    })
                })
                .collect(),
        })
    }

    /// How long the first responses `of` holds for took.
    fn waits(&self, of: impl Fn(&Of) -> bool) -> impl Iterator<Item = Duration> {
        self.first_responses
            .iter()
            .filter(move |response| of(&response.of))
            .map(|response| response.wait)
    }

    /// How long the solutions `of` holds for took.
    fn solved_in(&self, of: impl Fn(&Of) -> bool) -> impl Iterator<Item = Duration> {
        self.solutions
            .iter()
            .filter(move |solution| of(&solution.of))
            .map(Solution::time)
    }

    /// The wait for the first response, beside the period before when it is `compared`.
    pub(super) fn first_response(&self, compared: bool) -> TimeFigure {
        TimeFigure {
            time: Time::of(self.waits(|of| of.in_period)),
            before: compared.then(|| Time::of(self.waits(|of| !of.in_period))),
        }
    }

    /// The time to the solution, likewise.
    pub(super) fn solution(&self, compared: bool) -> TimeFigure {
        TimeFigure {
            time: Time::of(self.solved_in(|of| of.in_period)),
            before: compared.then(|| Time::of(self.solved_in(|of| !of.in_period))),
        }
    }

    fn time_spent(&self) -> TimeSpent {
        let mut spent = [Duration::ZERO; 4];
        let solutions = self.solutions.iter().filter(|s| s.of.in_period);
        for of_ticket in solutions.map(|solution| solution.spent) {
            for (sum, time) in spent.iter_mut().zip(of_ticket) {
                *sum = sum.saturating_add(time);
            }
        }
        let seconds = spent.map(Duration::whole_seconds);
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

    fn by_topic(&self, list: Vec<Topic>, filtered: Option<Uuid>) -> Vec<TimesOfTopic> {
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
        let mut topics = Vec::new();
        walk(list, filtered, &mut topics);
        // The tickets are gone through once, however many topics there are.
        let mut waits: HashMap<Option<Uuid>, Vec<Duration>> = HashMap::new();
        for response in self.first_responses.iter().filter(|r| r.of.in_period) {
            let of_topic = waits.entry(response.of.topic).or_default();
            of_topic.push(response.wait);
        }
        let mut solved: HashMap<Option<Uuid>, Vec<Duration>> = HashMap::new();
        for solution in self.solutions.iter().filter(|s| s.of.in_period) {
            let of_topic = solved.entry(solution.of.topic).or_default();
            of_topic.push(solution.time());
        }
        let times = |topic: Option<TicketTopic>, ids: &[Option<Uuid>]| {
            let of_these = |times: &HashMap<Option<Uuid>, Vec<Duration>>| {
                let of_topics = ids.iter().filter_map(|id| times.get(id));
                Time::of(of_topics.flatten().copied())
            };
            let times = TimesOfTopic {
                topic,
                first_response: of_these(&waits),
                solution: of_these(&solved),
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

/// How long the solution of `ticket` took by where the time went, from the `changes` before it in
/// order, counted `by`; none when it cannot be counted.
fn spent(ticket: &TicketRow, changes: &[ChangeRow], by: &CountedBy) -> Option<[Duration; 4]> {
    let mut spent = [Duration::ZERO; 4];
    let mut since = ticket.created_at;
    let mut on = Some(Spent::WorkedOn);
    let changes = changes
        .iter()
        .map(|change| (change.changed_at, Spent::since(&change.changed_to)));
    for (at, next) in changes.chain([(ticket.at, None)]) {
        if let Some(on) = on {
            let time = &mut spent[on as usize];
            *time = time.saturating_add(by.between(since, at).ok()?);
        }
        (since, on) = (at, next);
    }
    Some(spent)
}

/// How many of the tickets resolved in the period, and in the one before, were resolved with a
/// single reply, of those with one or more up to their solution.
async fn single_replies(
    db: &mut PgConnection,
    access: &CustomerAccess,
    filters: Filters,
    span: &Span,
) -> Result<[SingleReply; 2]> {
    let kept_since = migrations::state_changes_kept_since(&mut *db).await?;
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
        .bind(kept_since)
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

/// What the times of the tickets are counted by.
enum Counters {
    TheClock,
    /// The hours of the SLAs: of each version, and of the default SLA.
    Slas {
        versions: HashMap<Uuid, SlaHours>,
        default: SlaHours,
    },
}

/// The hours an SLA counts in: at all of them for the priorities it says, else in its coverage, which
/// is none when no time can be counted in it.
struct SlaHours {
    times: Times,
    coverage: Option<CountedBy>,
}

impl SlaHours {
    /// The hours `content` says, under the installation's `settings`, if it has any the core knows.
    fn new(content: &Content, settings: Option<&Settings>) -> SlaHours {
        let calculator = settings.and_then(|settings| content.calculator(settings).ok());
        SlaHours {
            times: content.times,
            coverage: calculator
                // In a coverage without hours no time passes, which would read as none taken.
                .filter(|calculator| {
                    let day = calculator.coverage.working_day(Counting::InCoverage);
                    day.is_ok()
                })
                .map(CountedBy::the_coverage_of),
        }
    }
}

impl Counters {
    /// What the times of `ticket` are counted by; none when they cannot be.
    fn of(&self, ticket: &TicketRow) -> Option<&CountedBy> {
        let Counters::Slas { versions, default } = self else {
            return Some(&CountedBy::TheClock);
        };
        let sla = match ticket.version {
            Some(version) => versions.get(&version)?,
            None => default,
        };
        match sla.times.of(ticket.priority).counting() {
            Counting::AtAllHours => Some(&CountedBy::TheClock),
            Counting::InCoverage => sla.coverage.as_ref(),
        }
    }
}

/// How the times are counted in the hours asked for, for tickets with `versions` of SLAs, and what
/// is said of it.
async fn counting_in(
    db: &mut PgConnection,
    asked: Hours,
    mut versions: Vec<Uuid>,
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
            return Ok((hours, Counters::TheClock));
        }
    };
    let settings = slas::stored_settings(&mut *db).await?.ok();
    versions.sort_unstable();
    versions.dedup();
    let versions = slas::contents(&mut *db, &versions).await?;
    let counters = Counters::Slas {
        versions: versions
            .into_iter()
            .map(|(version, content)| (version, SlaHours::new(&content, settings.as_ref())))
            .collect(),
        default: SlaHours::new(default, settings.as_ref()),
    };
    let day = default.coverage()?.working_day(Counting::InCoverage).ok();
    let hours = HoursCounted {
        counted: Hours::Sla,
        day_seconds: day.map(Duration::whole_seconds),
        default_sla,
    };
    Ok((hours, counters))
}

pub async fn times(
    db: &PgPool,
    access: &CustomerAccess,
    asked: Asked,
    filters: Filters,
    hours: Hours,
    now: OffsetDateTime,
) -> Result<TimesFigures> {
    let from = CountedFrom::ChangesOfState(access, filters);
    let span = Span::asked(db, asked, from, now).await?;
    let mut tx = one_moment(db).await?;
    let taken = Taken::read(&mut tx, access, filters, &span, hours).await?;
    let [single_reply, single_reply_before] =
        single_replies(&mut tx, access, filters, &span).await?;
    tx.commit().await?;
    let compared = span.covered.complete_from.is_none();
    Ok(TimesFigures {
        first_response: taken.first_response(compared),
        solution: taken.solution(compared),
        single_reply: SingleReplyFigure {
            single_reply,
            before: compared.then_some(single_reply_before),
        },
        first_response_bands: in_bands(taken.waits(|of| of.in_period), &FIRST_RESPONSE_BANDS),
        solution_bands: in_bands(taken.solved_in(|of| of.in_period), &SOLUTION_BANDS),
        time_spent: taken.time_spent(),
        by_priority: PRIORITIES
            .into_iter()
            .filter(|priority| filters.priority.is_none_or(|asked| asked == *priority))
            .map(|priority| {
                let counted = |of: &Of| of.in_period && of.priority == priority;
                TimesOfPriority {
                    priority,
                    first_response: Time::of(taken.waits(counted)),
                    solution: Time::of(taken.solved_in(counted)),
                }
            })
            .collect(),
        by_topic: taken.by_topic(topics::list(db).await?, filters.topic),
        covered: span.covered,
        hours: taken.hours,
    })
}
