//! The deadlines of each ticket (docs/domain-rules.md, "SLAs"; ADR 0019): that of the first
//! response, on a ticket from mail or from the portal, and that of the solution, both counted by the
//! version of the SLA the ticket took: from the ticket's opening and again, as deadlines of their
//! own, from each change of its priority and each move to another customer, the solution's of a
//! resolved ticket from when it is reopened after one. The due instant of each is worked out as it
//! starts and, for the solution's, whose time stops while the ticket waits or is resolved, again as it
//! runs on; where a deadline stands is read from that instant whenever someone looks, so that no job
//! has to run for one to show as at risk or missed.
//!
//! `statistics/what_if.rs` follows the deadlines again through the history of their tickets, with the
//! times of a draft of their SLA: a rule of when one starts, stops, runs on or ends that changes here
//! changes there too.
//!
//! Only agents are given them: neither add-ons nor requesters read a ticket's SLA or deadlines.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::customer_access::CustomerAccess;
use crate::error::Result;
use crate::slas::{Amount, Content};
use crate::tickets::{Priority, TicketOrigin, TicketState, is_a_reply};
use crate::working_time::{Calculator, Counting, NoAnswer};

/// What a deadline is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = TicketDeadlineKind)]
pub enum Kind {
    // In this order: of two deadlines due at the same instant the nearest is the first response's.
    /// The ticket's first response: it ends with the first reply an agent writes on the ticket.
    FirstResponse,
    /// The ticket's solution: it ends when the ticket is resolved.
    Solution,
}

impl Kind {
    pub(crate) const ALL: [Kind; 2] = [Kind::FirstResponse, Kind::Solution];
}

/// Where a deadline stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = TicketDeadlineState)]
pub enum State {
    /// Not ended, and not at risk as far as can be told: a deadline whose time left cannot be
    /// counted in the coverage, under a country or a time zone set since, is running until its due
    /// instant.
    Running,
    /// Not ended, and less of its time is left than the threshold of the ticket's customer.
    AtRisk,
    /// Its due instant passed before it ended, whether or not it has ended since.
    Missed,
    /// Not ended, with its time stopped while the ticket waits: it has no due instant until the
    /// ticket is open again, when it is due after what was left. Only a solution deadline stops.
    Stopped,
    /// It ended by its due instant, or while it was stopped.
    Met,
}

/// A deadline of a ticket, as it stands when it is read.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketDeadline {
    pub kind: Kind,
    /// When its time is used up; null while it is stopped, and on one met while it was. A solution
    /// deadline that ran on, after a wait or because the ticket was reopened, has another than
    /// before.
    #[serde(with = "time::serde::rfc3339::option")]
    pub due_at: Option<OffsetDateTime>,
    /// How much of its time is left, in whole seconds, counted as the deadline is: in the coverage
    /// of the ticket's SLA, or by the clock for a priority that counts at all hours. Null unless the
    /// deadline is running or at risk, and while what is left cannot be counted.
    pub seconds_left: Option<i64>,
    pub state: State,
    /// Whether it is the nearest of the ticket's deadlines: of those that have not ended, a missed
    /// one included, the one due first; when both are due at the same instant, the first response's.
    /// A stopped one never is, and no deadline of a ticket is when all have ended, as on a closed
    /// ticket.
    pub nearest: bool,
}

/// How a deadline that is given ended. One that ended as neither met nor missed is not.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
enum Outcome {
    Met,
    Missed,
}

/// Starts at `at` those of the deadlines of `kinds` that the ticket has, under the version of an SLA
/// it holds and with the priority, the origin and the state it has now, as its row says: the
/// solution's unless it is resolved, stopped while it waits; and, on a ticket from mail or from the
/// portal, whose requester awaits a reply, the first response's unless an agent replied already, or
/// resolved it with a note, as there was nobody to reply to, and it is resolved still; none of a
/// kind the version gives the priority no time for. The ticket has none of `kinds` that has not
/// ended, and is locked by the caller, or being opened.
///
/// When a due instant cannot be worked out, which a later change of the installation's settings can
/// bring about, for a time that counts at all hours too (docs/domain-rules.md, "SLAs"), the ticket
/// goes without that deadline and the log says so: what opens a ticket or changes it, a received
/// message above all, never waits for the settings to be put right.
pub(crate) async fn start(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    kinds: &[Kind],
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    #[derive(sqlx::FromRow)]
    struct Row {
        number: i64,
        origin: TicketOrigin,
        priority: Priority,
        state: TicketState,
        version: Option<Uuid>,
        /// Whether it is resolved with a note, written at the instant of the change.
        solved_in_a_note: bool,
        replied: bool,
    }
    let row: Row = sqlx::query_as(concat!(
        "SELECT t.number, t.origin, t.priority, t.state, t.sla_version_id AS version,
                t.state = 'resolved' AND EXISTS (
                    SELECT 1 FROM notes n
                    WHERE n.ticket_id = t.id AND n.author_id IS NOT NULL
                      AND n.created_at = (SELECT h.changed_at FROM ticket_history h
                                          WHERE h.ticket_id = t.id AND h.new_state = 'resolved'
                                          ORDER BY h.id DESC LIMIT 1)) AS solved_in_a_note,
                EXISTS (SELECT 1 FROM messages m WHERE m.ticket_id = t.id AND ",
        is_a_reply!("m"),
        ") AS replied
         FROM tickets t WHERE t.id = $1"
    ))
    .bind(ticket)
    .fetch_one(&mut **tx)
    .await?;
    let Some(version) = row.version else {
        return Ok(());
    };
    let awaits_a_reply = match row.origin {
        TicketOrigin::Mail | TicketOrigin::Portal => {
            !row.replied && !row.solved_in_a_note && row.state != TicketState::Closed
        }
        TicketOrigin::Agent | TicketOrigin::Addon => false,
    };
    let awaits_a_solution = matches!(row.state, TicketState::Open | TicketState::Waiting);
    let awaited = |kind: &Kind| match kind {
        Kind::FirstResponse => awaits_a_reply,
        Kind::Solution => awaits_a_solution,
    };
    if !kinds.iter().any(awaited) {
        return Ok(());
    }
    let content = content_of(tx, version).await?;
    let times = content.times.of(row.priority);
    let starting: Vec<(Kind, Amount)> = kinds
        .iter()
        .filter(|&kind| awaited(kind))
        .filter_map(|&kind| Some((kind, times.of(kind)?)))
        .collect();
    if starting.is_empty() {
        return Ok(());
    }
    let counting = times.counting();
    let calculator = calculator_of(tx, &content).await?;
    for (kind, time) in starting {
        let counted = calculator.as_ref().map_err(String::clone);
        let counted = counted.and_then(|calculator| {
            let counted = time.counted_from(calculator, counting, at);
            counted.map_err(|e| e.to_string())
        });
        let (working_time, due_at) = match counted {
            Ok(counted) => counted,
            Err(why) => {
                tracing::warn!(ticket = row.number, deadline = ?kind, sla_version = %version, why,
                    "a deadline of a ticket cannot be worked out: the ticket goes without it");
                continue;
            }
        };
        let stopped = kind == Kind::Solution && row.state == TicketState::Waiting;
        sqlx::query(
            "INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds,
                                           at_all_hours, due_at, used_microseconds,
                                           sla_version_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(ticket)
        .bind(kind)
        .bind(at)
        .bind(working_time.whole_seconds())
        .bind(counting == Counting::AtAllHours)
        .bind((!stopped).then_some(due_at))
        .bind(stopped.then_some(0_i64))
        .bind(version)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// The times of a ticket start again at `at`, as its priority has changed or it has moved to another
/// customer, and it holds the version of an SLA it takes from then on, or none: the deadlines that
/// have not ended end, and those the ticket has now start. A solution given before stays judged as it
/// was while the ticket is resolved, and its time starts again if the ticket is reopened ([`follow`]).
/// A closed ticket has no deadline to end or to start. The ticket is locked by the caller.
pub(crate) async fn start_again(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    end_all(tx, ticket, at).await?;
    replace_solution_met(tx, ticket).await?;
    start(tx, ticket, &Kind::ALL, at).await
}

/// A solution deadline met by an earlier solution of a ticket that is not resolved any more, and
/// that another one takes the place of, counts as neither met nor missed: the ticket is judged at
/// its last solution, and this deadline runs on no more.
async fn replace_solution_met(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE ticket_deadlines d SET outcome = 'neither'
         FROM tickets t
         WHERE t.id = d.ticket_id AND t.id = $1 AND t.state IN ('open', 'waiting')
           AND d.kind = $2 AND d.outcome = 'met'",
    )
    .bind(ticket)
    .bind(Kind::Solution)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Ends the deadline of `kind` of a ticket resolved, or replied to, at `at`, if it has one
/// that has not ended: missed after its due instant, else met, as one that is stopped is. One that
/// ended before stays as it ended, so that only the first reply counts. The ticket is locked by the
/// caller.
pub(crate) async fn end(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    kind: Kind,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE ticket_deadlines
         SET ended_at = $3, outcome = CASE WHEN $3 > due_at THEN 'missed' ELSE 'met' END
         WHERE ticket_id = $1 AND kind = $2 AND ended_at IS NULL",
    )
    .bind(ticket)
    .bind(kind)
    .bind(at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The deadlines of the ticket follow it as its state changes from `from` to `to` at `at`: the
/// solution's stops as the ticket starts to wait, runs on with what was left as it is open again,
/// whether it waited or was resolved, and ends as it is resolved; closing the ticket ends both. A
/// resolved ticket whose priority changed, or that moved, since it was resolved has the solution's
/// start again as it is reopened, or put in Waiting, instead of running on. The ticket is locked by
/// the caller, and its row and its history have the change already.
pub(crate) async fn follow(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    from: TicketState,
    to: TicketState,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    match to {
        TicketState::Open | TicketState::Waiting
            if from == TicketState::Resolved && changed_since_resolved(tx, ticket).await? =>
        {
            replace_solution_met(tx, ticket).await?;
            start(tx, ticket, &[Kind::Solution], at).await
        }
        TicketState::Open => stop_or_run_on(tx, ticket, Turn::RunsOn, at).await,
        TicketState::Waiting => stop_or_run_on(tx, ticket, Turn::Stops, at).await,
        TicketState::Resolved => end(tx, ticket, Kind::Solution, at).await,
        TicketState::Closed => end_all(tx, ticket, at).await,
    }
}

/// Whether the ticket's priority changed, or it moved to another customer, since it was last
/// resolved. Where the history does not hold that it was, it was so before the core kept one
/// (migration 0076), and any such change there is came after.
async fn changed_since_resolved(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM ticket_history h
             WHERE h.ticket_id = $1 AND num_nonnulls(h.new_priority, h.new_customer_id) = 1
               AND h.id > coalesce((SELECT max(r.id) FROM ticket_history r
                                    WHERE r.ticket_id = $1 AND r.new_state = 'resolved'), 0))",
    )
    .bind(ticket)
    .fetch_one(&mut **tx)
    .await
}

/// Ends the deadlines of the ticket that have not ended, as it is closed at `at`, as it is resolved
/// with nobody to reply to, or as others take their place then: missed after their due instant, else
/// neither met nor missed.
pub(crate) async fn end_all(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE ticket_deadlines
         SET ended_at = $2, outcome = CASE WHEN $2 > due_at THEN 'missed' ELSE 'neither' END
         WHERE ticket_id = $1 AND ended_at IS NULL",
    )
    .bind(ticket)
    .bind(at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// What the time of a solution deadline does as its ticket changes state.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Stops,
    RunsOn,
}

/// The time of a deadline, as its row keeps it.
enum TimeKept {
    /// It is used up at this instant.
    Until(OffsetDateTime),
    /// It is stopped, with this much of it used.
    Used(Duration),
}

/// Stops the time of the ticket's solution deadline at `at`, or has it run on from then with what
/// was left. One that was met did not use the time since, and has not ended any more; one missed,
/// also when it has not ended, stays missed. Of several solution deadlines only the last can run on:
/// it took the place of those before.
///
/// What is left of a time in the coverage is counted by the version the ticket took, under the
/// installation's settings as they are. When that has no answer, as in [`start`], the deadline stays
/// as it is and the log says so: what changes a ticket, a received message above all, never waits
/// for the settings to be put right. One left running is due when it was, and that wait is not given
/// back; one left stopped runs on after the next wait; one left met stays so, whenever the ticket is
/// resolved again, unless it waits or is reopened once more.
async fn stop_or_run_on(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    turn: Turn,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    #[derive(sqlx::FromRow)]
    struct Row {
        id: i64,
        working_seconds: i64,
        at_all_hours: bool,
        due_at: Option<OffsetDateTime>,
        used_microseconds: Option<i64>,
        ended_at: Option<OffsetDateTime>,
        number: i64,
        version: Option<Uuid>,
    }
    let row: Option<Row> = sqlx::query_as(
        "SELECT d.id, d.working_seconds, d.at_all_hours, d.due_at, d.used_microseconds, d.ended_at,
                t.number, t.sla_version_id AS version
         FROM ticket_deadlines d JOIN tickets t ON t.id = d.ticket_id
         WHERE d.id = (SELECT max(id) FROM ticket_deadlines WHERE ticket_id = $1 AND kind = $2)
           AND (d.outcome IS NULL OR d.outcome = 'met')",
    )
    .bind(ticket)
    .bind(Kind::Solution)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let kept = match (row.due_at, row.used_microseconds) {
        (Some(due_at), None) => TimeKept::Until(due_at),
        (None, Some(used)) => TimeKept::Used(Duration::microseconds(used)),
        _ => {
            let why = "a deadline is neither running nor stopped";
            return Err(sqlx::Error::Decode(why.into()));
        }
    };
    if row.ended_at.is_none() {
        let as_it_is = match kept {
            TimeKept::Until(due_at) => turn == Turn::RunsOn || at > due_at,
            TimeKept::Used(_) => turn == Turn::Stops,
        };
        if as_it_is {
            return Ok(());
        }
    }
    let counted_by = match row.version {
        _ if row.at_all_hours => Ok(CountedBy::TheClock),
        Some(version) => {
            let content = content_of(tx, version).await?;
            calculator_of(tx, &content)
                .await?
                .map(CountedBy::the_coverage_of)
        }
        None => Err("the ticket has no SLA".to_owned()),
    };
    let given = Duration::seconds(row.working_seconds);
    let left = match (&kept, &counted_by) {
        (TimeKept::Used(used), _) => Ok(given - *used),
        // Its time was used until now or, on one that was met, until then. Under settings changed
        // since, what is left can come to more than it was given.
        (TimeKept::Until(due_at), Ok(counted_by)) => counted_by
            .between(row.ended_at.unwrap_or(at), *due_at)
            .map(|left| left.min(given)),
        (TimeKept::Until(_), Err(why)) => Err(why.clone()),
    };
    let changed = left.and_then(|left| match turn {
        Turn::Stops => Ok(TimeKept::Used(given - left)),
        Turn::RunsOn => counted_by?.ends_at(at, left).map(TimeKept::Until),
    });
    let (due_at, used) = match changed {
        Ok(TimeKept::Until(due_at)) => (Some(due_at), None),
        Ok(TimeKept::Used(used)) => {
            let used = i64::try_from(used.whole_microseconds());
            (None, Some(used.map_err(|e| sqlx::Error::Encode(e.into()))?))
        }
        Err(why) => {
            tracing::warn!(ticket = row.number, deadline = ?Kind::Solution,
                sla_version = row.version.map(tracing::field::display), why,
                "what is left of a deadline of a ticket cannot be worked out: the ticket changes \
                 state and the deadline stays as it was");
            return Ok(());
        }
    };
    sqlx::query(
        "UPDATE ticket_deadlines
         SET due_at = $2, used_microseconds = $3, ended_at = NULL, outcome = NULL
         WHERE id = $1",
    )
    .bind(row.id)
    .bind(due_at)
    .bind(used)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// How the working time of a deadline that has started is counted. What has no answer says why, for
/// the log.
pub(crate) enum CountedBy {
    TheClock,
    ACoverage(Box<Calculator>),
}

impl CountedBy {
    pub(crate) fn the_coverage_of(calculator: Calculator) -> CountedBy {
        CountedBy::ACoverage(Box::new(calculator))
    }

    pub(crate) fn between(
        &self,
        from: OffsetDateTime,
        to: OffsetDateTime,
    ) -> std::result::Result<Duration, String> {
        match self {
            CountedBy::TheClock => Ok(to - from),
            CountedBy::ACoverage(calculator) => calculator
                .between(Counting::InCoverage, from, to)
                .map_err(|e| e.to_string()),
        }
    }

    pub(crate) fn ends_at(
        &self,
        start: OffsetDateTime,
        working_time: Duration,
    ) -> std::result::Result<OffsetDateTime, String> {
        match self {
            CountedBy::TheClock => start.checked_add(working_time).ok_or(NoAnswer::TooFar),
            CountedBy::ACoverage(calculator) => {
                calculator.ends_at(Counting::InCoverage, start, working_time)
            }
        }
        .map_err(|e| e.to_string())
    }
}

/// What the version `version` of an SLA says.
async fn content_of(tx: &mut Transaction<'_, Postgres>, version: Uuid) -> sqlx::Result<Content> {
    crate::slas::contents(tx, &[version])
        .await?
        .remove(&version)
        .ok_or_else(|| sqlx::Error::Decode("a version of an SLA says nothing".into()))
}

/// What `content` counts by under the installation's settings as they are now, or why it cannot.
async fn calculator_of(
    tx: &mut Transaction<'_, Postgres>,
    content: &Content,
) -> sqlx::Result<std::result::Result<Calculator, String>> {
    Ok(crate::slas::stored_settings(&mut **tx)
        .await?
        .and_then(|settings| content.calculator(&settings))
        .map_err(|e| e.to_string()))
}

/// The deadlines of each of `tickets` that has any, as they stand at `now`, in the order they started
/// in. One that ended as neither met nor missed, such as one another took the place of before it was
/// past, is not given.
pub async fn of_tickets(
    db: &PgPool,
    tickets: &[Uuid],
    now: OffsetDateTime,
) -> Result<HashMap<Uuid, Vec<TicketDeadline>>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        ticket_id: Uuid,
        kind: Kind,
        due_at: Option<OffsetDateTime>,
        working_seconds: i64,
        at_all_hours: bool,
        outcome: Option<Outcome>,
        version: Option<Uuid>,
        at_risk_below_percent: i16,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.ticket_id, d.kind, d.due_at, d.working_seconds, d.at_all_hours, d.outcome,
                t.sla_version_id AS version,
                coalesce(c.at_risk_below_percent, i.at_risk_below_percent) AS at_risk_below_percent
         FROM ticket_deadlines d
         JOIN tickets t ON t.id = d.ticket_id
         JOIN customers c ON c.id = t.customer_id
         CROSS JOIN installation_settings i
         WHERE d.ticket_id = ANY($1) AND d.outcome IS DISTINCT FROM 'neither'
         ORDER BY d.id",
    )
    .bind(tickets)
    .fetch_all(db)
    .await?;
    // Only for a deadline still to come is the time left counted, and only in a coverage does that
    // take a calculator.
    let to_come = |row: &Row| row.outcome.is_none() && row.due_at.is_some_and(|due| now <= due);
    let mut versions: Vec<Uuid> = rows
        .iter()
        .filter(|row| to_come(row) && !row.at_all_hours)
        .filter_map(|row| row.version)
        .collect();
    versions.sort_unstable();
    versions.dedup();
    let coverages = coverages(db, &versions).await?;
    // What a deadline comes in the order of; one that ended, or is stopped, has no part in it.
    let due_first = |row: &Row| {
        let due_at = row.due_at.filter(|_| row.outcome.is_none())?;
        Some((due_at, row.kind))
    };
    // A ticket has at most one deadline of a kind that has not ended.
    let mut nearest: HashMap<Uuid, (OffsetDateTime, Kind)> = HashMap::new();
    for row in &rows {
        let Some(due) = due_first(row) else {
            continue;
        };
        let first = nearest.entry(row.ticket_id).or_insert(due);
        *first = due.min(*first);
    }
    let mut deadlines: HashMap<Uuid, Vec<TicketDeadline>> = HashMap::new();
    for row in rows {
        // Counted only for a deadline still to come.
        let left = row.due_at.filter(|_| to_come(&row)).and_then(|due_at| {
            let counted_by = if row.at_all_hours {
                Some(&CountedBy::TheClock)
            } else {
                row.version.and_then(|version| coverages.get(&version))
            };
            counted_by.and_then(|by| by.between(now, due_at).ok())
        });
        let state = match (row.outcome, row.due_at) {
            (Some(Outcome::Met), _) => State::Met,
            (Some(Outcome::Missed), _) => State::Missed,
            (None, None) => State::Stopped,
            (None, Some(due_at)) if now > due_at => State::Missed,
            (None, Some(_)) => match left {
                Some(left) if is_at_risk(left, row.working_seconds, row.at_risk_below_percent) => {
                    State::AtRisk
                }
                // Also when what is left cannot be counted: the due instant still holds.
                _ => State::Running,
            },
        };
        let due = due_first(&row);
        deadlines
            .entry(row.ticket_id)
            .or_default()
            .push(TicketDeadline {
                kind: row.kind,
                due_at: row.due_at,
                seconds_left: left.map(Duration::whole_seconds),
                state,
                nearest: due.is_some() && nearest.get(&row.ticket_id) == due.as_ref(),
            });
    }
    Ok(deadlines)
}

/// The SQL condition that the ticket `t` can be at risk now, as [`at_risk_now`] tells: it is open or
/// waiting, with a deadline that has not ended and is not stopped. Expands to a literal, to put into
/// `concat!`.
macro_rules! can_be_at_risk {
    () => {
        concat!(
            $crate::statistics::still_open!("t.state"),
            " AND EXISTS (SELECT 1 FROM ticket_deadlines d
                          WHERE d.ticket_id = t.id AND d.ended_at IS NULL AND d.due_at IS NOT NULL)"
        )
    };
}
pub(crate) use can_be_at_risk;

/// Why a ticket is among those at risk now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Risk {
    /// A deadline of it is at risk, and none that has not ended is missed.
    AtRisk,
    /// It has a deadline missed and not ended yet.
    Missed,
}

/// Those of `tickets` that are at risk at `now`, and why: the one reading of it for the statistics,
/// the ticket list and its count. All of `tickets` meet `can_be_at_risk!`.
pub(crate) async fn at_risk_now(
    db: &PgPool,
    tickets: &[Uuid],
    now: OffsetDateTime,
) -> Result<HashMap<Uuid, Risk>> {
    let risk = |of_ticket: &[TicketDeadline]| {
        // A missed one that ended is no risk any more: of those not ended, the one missed is the
        // nearest.
        let missed = |d: &TicketDeadline| d.state == State::Missed && d.nearest;
        if of_ticket.iter().any(missed) {
            Some(Risk::Missed)
        } else {
            let at_risk = of_ticket.iter().any(|d| d.state == State::AtRisk);
            at_risk.then_some(Risk::AtRisk)
        }
    };
    let deadlines = of_tickets(db, tickets, now).await?;
    Ok(deadlines
        .into_iter()
        .filter_map(|(ticket, deadlines)| Some((ticket, risk(&deadlines)?)))
        .collect())
}

/// The tickets within `access` that are at risk at `now`, and why.
pub(crate) async fn at_risk_within(
    db: &PgPool,
    access: &CustomerAccess,
    now: OffsetDateTime,
) -> Result<HashMap<Uuid, Risk>> {
    let tickets: Vec<Uuid> = sqlx::query_scalar(concat!(
        "SELECT t.id FROM tickets t
         WHERE ($1::uuid[] IS NULL OR t.customer_id = ANY($1)) AND ",
        can_be_at_risk!()
    ))
    .bind(access.narrowing())
    .fetch_all(db)
    .await?;
    at_risk_now(db, &tickets, now).await
}

/// Whether the working time left is less than `below_percent` hundredths of the working time given.
pub(crate) fn is_at_risk(left: Duration, given_seconds: i64, below_percent: i16) -> bool {
    let given = i128::from(given_seconds) * 1_000_000_000;
    left.whole_nanoseconds() * 100 < given * i128::from(below_percent)
}

/// What each of `versions` counts by, under the installation's settings as they are now; without
/// those that can count nothing under them.
async fn coverages(db: &PgPool, versions: &[Uuid]) -> Result<HashMap<Uuid, CountedBy>> {
    if versions.is_empty() {
        return Ok(HashMap::new());
    }
    let mut db = db.acquire().await?;
    let Ok(settings) = crate::slas::stored_settings(&mut *db).await? else {
        return Ok(HashMap::new());
    };
    Ok(crate::slas::contents(&mut db, versions)
        .await?
        .into_iter()
        .filter_map(|(version, content)| {
            let calculator = content.calculator(&settings).ok()?;
            Some((version, CountedBy::the_coverage_of(calculator)))
        })
        .collect())
}
