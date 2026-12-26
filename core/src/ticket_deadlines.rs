//! The deadlines of each ticket (docs/domain-rules.md, "SLAs"; ADR 0019): that of the first
//! response, on a ticket from mail or from the portal, and that of the solution, both counted from
//! the ticket's opening by the version of the SLA the ticket took. The due instant of each is worked
//! out once, as it starts; where a deadline stands is read from that instant whenever someone looks,
//! so that no job has to run for one to show as at risk or missed.
//!
//! Only agents are given them: neither add-ons nor requesters read a ticket's SLA or deadlines.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::Result;
use crate::tickets::{Priority, TicketOrigin};
use crate::working_time::{Calculator, Counting};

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
    /// It ended by its due instant.
    Met,
}

/// A deadline of a ticket, as it stands when it is read.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct TicketDeadline {
    pub kind: Kind,
    /// When its time is used up; it does not change once worked out.
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub state: State,
    /// Whether it is the nearest of the ticket's deadlines: of those that have not ended, a missed
    /// one included, the one due first; when both are due at the same instant, the first response's.
    /// No deadline of a ticket is when all have ended, as on a closed ticket.
    pub nearest: bool,
}

/// How a deadline ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
enum Outcome {
    Met,
    Missed,
}

/// Starts the deadlines of the ticket numbered `number`, opened at `at` from `origin` with
/// `priority`, which took the version `version` of an SLA: the solution's and, on a ticket from mail
/// or from the portal, whose requester awaits a reply, the first response's; none of a kind the
/// version gives the priority no time for. When a due instant cannot be worked out, which a later
/// change of the installation's settings can bring about, for a time that counts at all hours too
/// (docs/domain-rules.md, "SLAs"), the ticket goes without that deadline and the log says so: what
/// opens a ticket, a received message above all, never waits for the settings to be put right.
pub(crate) async fn start(
    tx: &mut Transaction<'_, Postgres>,
    ticket: Uuid,
    number: i64,
    version: Uuid,
    origin: TicketOrigin,
    priority: Priority,
    at: OffsetDateTime,
) -> sqlx::Result<()> {
    let content = crate::slas::contents(tx, &[version])
        .await?
        .remove(&version)
        .ok_or_else(|| sqlx::Error::Decode("a version of an SLA says nothing".into()))?;
    let times = content.times.of(priority);
    let first_response = match origin {
        TicketOrigin::Mail | TicketOrigin::Portal => times.first_response,
        TicketOrigin::Agent | TicketOrigin::Addon => None,
    };
    if first_response.is_none() && times.solution.is_none() {
        return Ok(());
    }
    let counting = times.counting();
    let calculator = crate::slas::stored_settings(&mut **tx)
        .await?
        .and_then(|settings| content.calculator(&settings))
        .map_err(|e| e.to_string());
    for (kind, time) in [
        (Kind::FirstResponse, first_response),
        (Kind::Solution, times.solution),
    ] {
        let Some(time) = time else {
            continue;
        };
        let counted = calculator.as_ref().map_err(String::clone);
        let counted = counted.and_then(|calculator| {
            let counted = time.counted_from(calculator, counting, at);
            counted.map_err(|e| e.to_string())
        });
        let (working_time, due_at) = match counted {
            Ok(counted) => counted,
            Err(why) => {
                tracing::warn!(ticket = number, deadline = ?kind, sla_version = %version, why,
                    "a deadline of a ticket cannot be worked out: the ticket is opened without it");
                continue;
            }
        };
        sqlx::query(
            "INSERT INTO ticket_deadlines (ticket_id, kind, started_at, working_seconds,
                                           at_all_hours, due_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(ticket)
        .bind(kind)
        .bind(at)
        .bind(working_time.whole_seconds())
        .bind(counting == Counting::AtAllHours)
        .bind(due_at)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

/// Ends the deadline of `kind` of a ticket resolved, or replied to, at `at`, if it has one
/// that has not ended: met by its due instant, missed after it. One that ended before stays as it
/// ended, so that only the first reply counts. The ticket is locked by the caller.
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

/// The deadlines of each of `tickets` that has any, as they stand at `now`. A ticket closed without
/// being resolved, or without a reply, is judged as it was closed: a deadline that had not ended is
/// missed when it was past its due instant by then, and else counts as neither met nor missed, and
/// is not given.
pub async fn of_tickets(
    db: &PgPool,
    tickets: &[Uuid],
    now: OffsetDateTime,
) -> Result<HashMap<Uuid, Vec<TicketDeadline>>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        ticket_id: Uuid,
        kind: Kind,
        due_at: OffsetDateTime,
        working_seconds: i64,
        at_all_hours: bool,
        outcome: Option<Outcome>,
        version: Option<Uuid>,
        at_risk_below_percent: i16,
    }
    // A closed ticket's turn is since it was closed.
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.ticket_id, d.kind, d.due_at, d.working_seconds, d.at_all_hours,
                CASE WHEN t.state = 'closed' THEN coalesce(d.outcome, 'missed')
                     ELSE d.outcome END AS outcome,
                t.sla_version_id AS version,
                coalesce(c.at_risk_below_percent, i.at_risk_below_percent) AS at_risk_below_percent
         FROM ticket_deadlines d
         JOIN tickets t ON t.id = d.ticket_id
         JOIN customers c ON c.id = t.customer_id
         CROSS JOIN installation_settings i
         WHERE d.ticket_id = ANY($1)
           AND (d.outcome IS NOT NULL OR t.state <> 'closed' OR t.turn_since > d.due_at)
         ORDER BY d.id",
    )
    .bind(tickets)
    .fetch_all(db)
    .await?;
    // Only for a deadline still to come is the time left counted, and only in a coverage does that
    // take a calculator.
    let to_come = |row: &Row| row.outcome.is_none() && now <= row.due_at;
    let mut versions: Vec<Uuid> = rows
        .iter()
        .filter(|row| to_come(row) && !row.at_all_hours)
        .filter_map(|row| row.version)
        .collect();
    versions.sort_unstable();
    versions.dedup();
    let calculators = calculators(db, &versions).await?;
    // A ticket has at most one deadline of a kind that has not ended.
    let mut nearest: HashMap<Uuid, (OffsetDateTime, Kind)> = HashMap::new();
    for row in rows.iter().filter(|row| row.outcome.is_none()) {
        let due = (row.due_at, row.kind);
        let first = nearest.entry(row.ticket_id).or_insert(due);
        *first = due.min(*first);
    }
    let mut deadlines: HashMap<Uuid, Vec<TicketDeadline>> = HashMap::new();
    for row in rows {
        let state = match row.outcome {
            Some(Outcome::Met) => State::Met,
            Some(Outcome::Missed) => State::Missed,
            None if !to_come(&row) => State::Missed,
            None => {
                let left = if row.at_all_hours {
                    Some(row.due_at - now)
                } else {
                    row.version
                        .and_then(|version| calculators.get(&version))
                        .and_then(|counted_by| {
                            let in_coverage = Counting::InCoverage;
                            counted_by.between(in_coverage, now, row.due_at).ok()
                        })
                };
                match left {
                    Some(left)
                        if is_at_risk(left, row.working_seconds, row.at_risk_below_percent) =>
                    {
                        State::AtRisk
                    }
                    // Also when what is left cannot be counted: the due instant still holds.
                    _ => State::Running,
                }
            }
        };
        deadlines
            .entry(row.ticket_id)
            .or_default()
            .push(TicketDeadline {
                kind: row.kind,
                due_at: row.due_at,
                state,
                nearest: row.outcome.is_none()
                    && nearest.get(&row.ticket_id) == Some(&(row.due_at, row.kind)),
            });
    }
    Ok(deadlines)
}

/// Whether the working time left is less than `below_percent` hundredths of the working time given.
fn is_at_risk(left: Duration, given_seconds: i64, below_percent: i16) -> bool {
    let given = i128::from(given_seconds) * 1_000_000_000;
    left.whole_nanoseconds() * 100 < given * i128::from(below_percent)
}

/// What each of `versions` counts by, under the installation's settings as they are now; without
/// those that can count nothing under them.
async fn calculators(db: &PgPool, versions: &[Uuid]) -> Result<HashMap<Uuid, Calculator>> {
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
        .filter_map(|(version, content)| Some((version, content.calculator(&settings).ok()?)))
        .collect())
}
