//! How the deadlines of the last 90 days would have gone with another content of their SLA
//! (docs/domain-rules.md, "Statistics" and "SLAs"; ADR 0019), for who edits it to see before saving.
//! Each deadline is followed again through what happened to its ticket, as `ticket_deadlines` followed
//! it then, with the time that the draft gives and counted in the draft's hours. Nothing is written.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::{Stream, TryStreamExt};
use serde::Serialize;
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use tokio::task::coop::consume_budget;
use utoipa::ToSchema;
use uuid::Uuid;

use super::export::{GIVEN_UP, limit_each_query};
use super::{Asked, Days, Ended, EndedOfBoth, PRIORITIES, Period, Share, one_moment};
use crate::error::Result;
use crate::slas::{self, Content, Times};
use crate::ticket_deadlines::Kind;
use crate::tickets::{Priority, TicketState, is_a_reply};
use crate::working_time::{Calculator, Counting, NoAnswer};

/// How many days are looked back on, of which today is the last: the longest ready-made period of days
/// of the statistics, so that the figures there can be read beside these.
const DAYS: u16 = 90;

/// How the deadlines an SLA gave went in the last 90 days, beside how they would have gone had the SLA
/// said what the draft says: of every customer, whichever its ticket has now.
///
/// As they were, a deadline counts as in the SLA tab of the statistics: ended as met or as missed in
/// those days, or past its due instant and not ended, which is missed today. As they would have been,
/// every deadline that ended in those days counts, also one that ended then as neither, and every one
/// that has not ended, by the same rules: how many there are may differ, as with less time one that a
/// change of priority ended was missed already, and with none there is no deadline. A time given to a
/// priority that had none counts nothing: there was no deadline to follow. One that has not ended and,
/// followed again, would have before those days is of then, and is left out.
///
/// The shares can differ also when the draft says what the SLA says: a deadline keeps the due instant it
/// was given, by the version of the SLA (`by_earlier_versions`) and in the country and time zone of the
/// installation of then, while it is followed again in those of now.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = SlaWhatIf)]
pub struct WhatIf {
    period: Period,
    /// The installation's share of deadlines to respect, in hundredths, as it is now.
    to_respect_percent: i16,
    first_response: WasAndWouldBe,
    solution: WasAndWouldBe,
    /// By the priority the ticket had while the deadline counted, which is the one the SLA gave it a
    /// time for, whatever its priority now: the most urgent first, every one.
    by_priority: Vec<WhatIfOfPriority>,
    /// How many of the deadlines counted as they were had been given by the SLA as it read before its
    /// latest version: for those the two shares can differ also when the draft changes nothing, as they
    /// can after a change of the installation's country or time zone, which is not counted here.
    by_earlier_versions: i64,
}

/// A share of deadlines met, as it was and as it would have been.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = SlaWhatIfShares)]
pub struct WasAndWouldBe {
    was: Share,
    would_be: Share,
}

/// The deadlines of the tickets of a priority.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = SlaWhatIfOfPriority)]
pub struct WhatIfOfPriority {
    priority: Priority,
    first_response: WasAndWouldBe,
    solution: WasAndWouldBe,
}

/// A deadline that ended in the days looked back on, or that has not ended.
#[derive(sqlx::FromRow)]
struct Row {
    ticket_id: Uuid,
    kind: Kind,
    started_at: OffsetDateTime,
    ended_at: Option<OffsetDateTime>,
    /// Whether it counts as it was; and then, whether as met.
    counts: bool,
    met: bool,
    /// Of a first response that ended, whether by a reply.
    replied: bool,
    by_earlier_version: bool,
    /// The priority and the state its ticket has now.
    priority: Priority,
    state: TicketState,
}

/// A change in the history of a ticket: of its state, or else of its priority or its customer, with
/// which its times start again.
#[derive(sqlx::FromRow)]
struct Change {
    changed_at: OffsetDateTime,
    old_state: Option<TicketState>,
    new_state: Option<TicketState>,
    old_priority: Option<Priority>,
}

#[derive(sqlx::FromRow)]
struct ChangeOfTicket {
    ticket_id: Uuid,
    #[sqlx(flatten)]
    change: Change,
}

/// How a deadline would stand now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Met,
    /// With when it ended, if it has.
    Missed(Option<OffsetDateTime>),
    /// It has not ended and is not past, or it ended as neither met nor missed.
    NotCounted,
}

/// Tells a count that its answer is of no use any more, whichever thread it is on.
#[derive(Debug, Clone, Default)]
pub struct GivenUp(Arc<AtomicBool>);

impl GivenUp {
    pub fn give_up(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_given_up(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// How much a count may take.
pub struct Limited {
    /// How long the database may take over each query.
    pub for_a_query: std::time::Duration,
    pub given_up: GivenUp,
}

/// The rows as they come; none once they are given up, or when the database takes too long over them.
async fn gathered<T>(
    mut rows: impl Stream<Item = sqlx::Result<T>> + Unpin,
    given_up: &GivenUp,
) -> Result<Option<Vec<T>>> {
    let mut all = Vec::new();
    while !given_up.is_given_up() {
        match rows.try_next().await {
            Ok(Some(row)) => all.push(row),
            Ok(None) => return Ok(Some(all)),
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some(GIVEN_UP) => break,
            Err(e) => return Err(e.into()),
        }
        // Rows that are there already do not make the task wait: it lets others run every so many.
        consume_budget().await;
    }
    Ok(None)
}

/// How the deadlines given by the SLA `sla` in the last 90 days went, and would have gone had it said
/// `draft`; none when it is given up, or takes longer than it may. Refused as editing the SLA so is.
pub async fn what_if(
    db: &PgPool,
    sla: Uuid,
    draft: &Content,
    Limited {
        for_a_query,
        given_up,
    }: Limited,
    now: OffsetDateTime,
) -> Result<Option<WhatIf>> {
    let mut tx = one_moment(db).await?;
    limit_each_query(&mut tx, for_a_query).await?;
    // The SLA before what is asked of it, as when it is edited.
    slas::require_editable(&mut tx, sla).await?;
    let settings = slas::stored_settings(&mut *tx).await??;
    let calculator = draft.checked_calculator(&settings, now)?;
    let zone = &calculator.time_zone;
    let days = Days::asked(Asked::LastDays(DAYS), zone.day_at(now)?)?;
    let from = zone.start_of(days.from)?;
    let end = zone.start_of(days.to.next_day().ok_or(NoAnswer::TooFar)?)?;
    let rows = sqlx::query_as(concat!(
        "SELECT d.ticket_id, d.kind, d.started_at, d.ended_at,
                coalesce(",
        deadline_counts!("$2", "$3", "$4"),
        ", false) AS counts,
                coalesce(d.outcome = 'met', false) AS met,
                d.kind = 'first_response' AND EXISTS (
                    SELECT 1 FROM messages m
                    WHERE m.ticket_id = d.ticket_id AND m.created_at <= d.ended_at AND ",
        is_a_reply!("m"),
        ") AS replied,
                v.number < (SELECT max(number) FROM sla_versions WHERE sla_id = $1)
                    AS by_earlier_version,
                t.priority, t.state
         FROM ticket_deadlines d
         JOIN sla_versions v ON v.id = d.sla_version_id
         JOIN tickets t ON t.id = d.ticket_id
         WHERE v.sla_id = $1
           AND (d.ended_at IS NULL OR d.ended_at >= $2 AND d.ended_at < $3)"
    ))
    .bind(sla)
    .bind(from)
    .bind(end)
    .bind(now)
    // Planned for this SLA, as the reads of the tabs are for their filters.
    .persistent(false)
    .fetch(&mut *tx);
    let Some(rows): Option<Vec<Row>> = gathered(rows, &given_up).await? else {
        return Ok(None);
    };
    let mut tickets: Vec<Uuid> = rows.iter().map(|row| row.ticket_id).collect();
    tickets.sort_unstable();
    tickets.dedup();
    let changes = sqlx::query_as(
        "SELECT ticket_id, changed_at, old_state, new_state, old_priority
         FROM ticket_history
         WHERE ticket_id = ANY($1)
           AND num_nonnulls(new_state, new_priority, new_customer_id) > 0
         ORDER BY id",
    )
    .bind(tickets)
    .fetch(&mut *tx);
    let Some(changes): Option<Vec<ChangeOfTicket>> = gathered(changes, &given_up).await? else {
        return Ok(None);
    };
    tx.commit().await?;

    let times = draft.times;
    // Months of a large help desk take a while to follow: not on a thread that other requests need.
    let followed = tokio::task::spawn_blocking(move || {
        let mut of_tickets: HashMap<Uuid, Vec<Change>> = HashMap::new();
        for ChangeOfTicket { ticket_id, change } in changes {
            of_tickets.entry(ticket_id).or_default().push(change);
        }
        let follower = Follower {
            calculator,
            times,
            now,
        };
        let mut counted = Counted::default();
        for row in &rows {
            // Whoever stops waiting for this thread does not stop it.
            if given_up.is_given_up() {
                return None;
            }
            let changes = of_tickets
                .get(&row.ticket_id)
                .map_or(&[][..], Vec::as_slice);
            counted.add(row, changes, &follower, from);
        }
        Some(counted)
    });
    let counted = followed.await?;
    Ok(counted.map(|counted| counted.told(days.period(), settings.deadlines_to_respect_percent)))
}

/// The deadlines counted, of each of [`PRIORITIES`] in its order: as they were and as they would have
/// been.
#[derive(Default)]
struct Counted {
    of_priorities: [(EndedOfBoth, EndedOfBoth); PRIORITIES.len()],
    by_earlier_versions: i64,
}

impl Counted {
    fn add(&mut self, row: &Row, changes: &[Change], follower: &Follower, from: OffsetDateTime) {
        // Those of before it started, and what started it.
        let before = changes.partition_point(|change| change.changed_at <= row.started_at);
        let since = &changes[before..];
        let priority = since
            .iter()
            .find_map(|change| change.old_priority)
            .unwrap_or(row.priority);
        let Some((was, would_be)) = PRIORITIES
            .iter()
            .position(|each| *each == priority)
            .map(|at| &mut self.of_priorities[at])
        else {
            return;
        };
        if row.counts {
            count(was, row.kind, row.met);
            self.by_earlier_versions += i64::from(row.by_earlier_version);
        }
        // Where the core has no answer it gives no deadline.
        let fate = follower.fate(row, priority, since);
        match fate.unwrap_or(Fate::NotCounted) {
            Fate::Met => count(would_be, row.kind, true),
            // One that has not ended, and would have before the days looked back on, is of then.
            Fate::Missed(Some(ended)) if row.ended_at.is_none() && ended < from => {}
            Fate::Missed(_) => count(would_be, row.kind, false),
            Fate::NotCounted => {}
        }
    }

    fn told(self, period: Period, to_respect_percent: i16) -> WhatIf {
        let shares = |was: Ended, would_be: Ended| WasAndWouldBe {
            was: was.share(to_respect_percent),
            would_be: would_be.share(to_respect_percent),
        };
        let all = |of: fn(&(EndedOfBoth, EndedOfBoth)) -> Ended| {
            let each = self.of_priorities.iter().map(of);
            each.fold(Ended::default(), |sum, ended| Ended {
                met: sum.met + ended.met,
                missed: sum.missed + ended.missed,
            })
        };
        WhatIf {
            period,
            to_respect_percent,
            first_response: shares(
                all(|(was, _)| was.first_response),
                all(|(_, would_be)| would_be.first_response),
            ),
            solution: shares(
                all(|(was, _)| was.solution),
                all(|(_, would_be)| would_be.solution),
            ),
            by_priority: PRIORITIES
                .into_iter()
                .zip(self.of_priorities)
                .map(|(priority, (was, would_be))| WhatIfOfPriority {
                    priority,
                    first_response: shares(was.first_response, would_be.first_response),
                    solution: shares(was.solution, would_be.solution),
                })
                .collect(),
            by_earlier_versions: self.by_earlier_versions,
        }
    }
}

fn count(into: &mut EndedOfBoth, kind: Kind, met: bool) {
    let ended = match kind {
        Kind::FirstResponse => &mut into.first_response,
        Kind::Solution => &mut into.solution,
    };
    if met {
        ended.met += 1;
    } else {
        ended.missed += 1;
    }
}

/// Follows deadlines with the times of a draft, counted in its hours.
struct Follower {
    calculator: Calculator,
    times: Times,
    now: OffsetDateTime,
}

impl Follower {
    /// How the deadline `row` of a ticket that then had `priority` would stand, after what changed on
    /// the ticket `since` it started.
    fn fate(
        &self,
        row: &Row,
        priority: Priority,
        since: &[Change],
    ) -> std::result::Result<Fate, NoAnswer> {
        let times = self.times.of(priority);
        let Some(time) = times.of(row.kind) else {
            return Ok(Fate::NotCounted);
        };
        let counting = times.counting();
        let given = time.working_time(&self.calculator.coverage, counting)?;
        match row.kind {
            Kind::FirstResponse => self.first_response(row, counting, given),
            Kind::Solution => self.solution(row, counting, given, since),
        }
    }

    /// Nothing stops a first response, and what ended it does not depend on the time it was given.
    fn first_response(
        &self,
        row: &Row,
        counting: Counting,
        given: Duration,
    ) -> std::result::Result<Fate, NoAnswer> {
        let until = row.ended_at.unwrap_or(self.now);
        let left = self.left(counting, given, row.started_at, until)?;
        Ok(match left {
            None => Fate::Missed(row.ended_at),
            Some(_) if row.replied => Fate::Met,
            Some(_) => Fate::NotCounted,
        })
    }

    /// A solution's time stops and runs on with the ticket, and one met runs on when the ticket is
    /// reopened, while one missed stays so: what ended it depends on the time it was given.
    fn solution(
        &self,
        row: &Row,
        counting: Counting,
        given: Duration,
        since: &[Change],
    ) -> std::result::Result<Fate, NoAnswer> {
        let state = since.iter().find_map(|change| change.old_state);
        let waiting = state.unwrap_or(row.state) == TicketState::Waiting;
        let mut left = given;
        // Since when its time runs; none while it is stopped, or the ticket is resolved.
        let mut runs_from = (!waiting).then_some(row.started_at);
        let mut late = false;
        // Whether it is met, by a solution that stands; and whether the ticket changed priority or
        // moved after that one, so that another deadline takes its place if the ticket is reopened.
        let mut met = false;
        let mut starts_again = false;
        for change in since {
            let at = change.changed_at;
            if let Some(from) = runs_from {
                match self.left(counting, left, from, at)? {
                    Some(still) => (left, runs_from) = (still, Some(at)),
                    None => (late, runs_from) = (true, None),
                }
            }
            match change.new_state {
                None if met => starts_again = true,
                Some(TicketState::Closed) if met => return Ok(Fate::Met),
                Some(_) if starts_again => return Ok(Fate::NotCounted),
                Some(TicketState::Resolved) | Some(TicketState::Closed) | None if late => {
                    return Ok(Fate::Missed(Some(at)));
                }
                Some(TicketState::Closed) | None => return Ok(Fate::NotCounted),
                Some(TicketState::Resolved) => (met, runs_from) = (true, None),
                Some(TicketState::Open) => (met, runs_from) = (false, (!late).then_some(at)),
                Some(TicketState::Waiting) => (met, runs_from) = (false, None),
            }
        }
        if met {
            return Ok(Fate::Met);
        }
        if let Some(from) = runs_from {
            late = self.left(counting, left, from, self.now)?.is_none();
        }
        Ok(if late {
            Fate::Missed(None)
        } else {
            Fate::NotCounted
        })
    }

    /// What is left at `at` of a time of which `left` was left at `from`; none past its due instant.
    ///
    /// The time that went by is counted first, and the due instant only once it is reached, which
    /// walks no day after `at`: a draft can give years.
    fn left(
        &self,
        counting: Counting,
        left: Duration,
        from: OffsetDateTime,
        at: OffsetDateTime,
    ) -> std::result::Result<Option<Duration>, NoAnswer> {
        let used = self.calculator.between(counting, from, at)?;
        if used < left {
            return Ok(Some(left - used));
        }
        // All of it is used also from the due instant to the next opening, when it is past already.
        let due = self.calculator.ends_at(counting, from, left)?;
        Ok((at <= due).then_some(Duration::ZERO))
    }
}
