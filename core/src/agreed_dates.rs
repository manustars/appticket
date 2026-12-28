//! The automatic return to Open (docs/domain-rules.md, "Tickets"; ADR 0020): a ticket waiting for
//! an intervention agreed for a date returns to Open on that day, as the coverage of its SLA starts,
//! so that it is among those to act on when the day's work does. Nobody makes the change: the
//! history, and the add-ons told of it, say that the product did.

use std::collections::HashMap;
use std::time::Duration;

use sqlx::PgPool;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::clock::Clock;
use crate::error::Result;
use crate::solution::Written;
use crate::ticket_history::{self, Changer};
use crate::tickets::change_state;
use crate::waiting::{NewState, WaitingReason};
use crate::working_time::TimeZone;

/// How many tickets are read at a time.
const PAGE: i64 = 200;

/// Returns to Open the tickets whose agreed date has come: at once, and again each time `interval` has
/// passed. What goes wrong is in the log, and is tried again the next time.
pub async fn return_every(db: PgPool, clock: Clock, interval: Duration) {
    loop {
        match return_due(&db, &clock).await {
            Ok(0) => {}
            Ok(n) => {
                tracing::info!(
                    tickets = n,
                    "tickets returned to Open for their agreed date"
                );
            }
            Err(error) => tracing::warn!(
                error = format!("{error:#}"),
                "returning tickets to Open for their agreed date failed"
            ),
        }
        tokio::time::sleep(interval).await;
    }
}

/// A ticket waiting for an intervention agreed for a date, as it was read.
#[derive(sqlx::FromRow)]
struct Agreed {
    id: Uuid,
    number: i64,
    date: Date,
    /// The version of an SLA the ticket holds, if any.
    version: Option<Uuid>,
}

/// Returns to Open every ticket whose agreed date has come, each on its own, so that one that fails,
/// which the log names, or that another change holds, which is tried again the next time, keeps no
/// other waiting; how many returned. Several runs can overlap, as those of two replicas of the core
/// do: each ticket returns once.
///
/// Without a time zone the core knows no day can be told to have come: nothing returns until one is
/// set.
pub async fn return_due(db: &PgPool, clock: &Clock) -> Result<usize> {
    return_due_by(db, clock, PAGE).await
}

/// [`return_due`], reading `page` tickets at a time.
pub(crate) async fn return_due_by(db: &PgPool, clock: &Clock, page: i64) -> Result<usize> {
    let now = clock.now();
    let time_zone = crate::slas::installation_time_zone(db).await?;
    let today = time_zone.day_at(now)?;
    // When today's tickets return, by the version of an SLA they hold; none where it cannot be told.
    let mut starts: HashMap<Option<Uuid>, Option<OffsetDateTime>> = HashMap::new();
    let mut returned = 0;
    // From one page to the next also past the tickets that are left as they are.
    let mut after = 0;
    loop {
        // Only an intervention agreed for a date has one.
        let tickets: Vec<Agreed> = sqlx::query_as(
            "SELECT id, number, agreed_date AS date, sla_version_id AS version FROM tickets
             WHERE agreed_date <= $1 AND number > $2 ORDER BY number LIMIT $3",
        )
        .bind(today)
        .bind(after)
        .bind(page)
        .fetch_all(db)
        .await?;
        let Some(last) = tickets.last() else {
            return Ok(returned);
        };
        after = last.number;
        for ticket in &tickets {
            if ticket.date == today {
                let start = match starts.get(&ticket.version) {
                    Some(start) => *start,
                    None => {
                        let start = start_of(db, today, &time_zone, ticket.version).await;
                        let start = start.inspect_err(|error| {
                            tracing::warn!(
                                sla_version = ticket.version.map(tracing::field::display),
                                error = format!("{error:#}"),
                                "when the coverage of an SLA starts today cannot be told: its \
                                 tickets waiting for today do not return to Open"
                            );
                        });
                        *starts.entry(ticket.version).or_insert(start.ok())
                    }
                };
                if start.is_none_or(|start| now < start) {
                    continue;
                }
            }
            match return_one(db, clock, ticket).await {
                Ok(true) => returned += 1,
                Ok(false) => {}
                Err(error) => tracing::warn!(
                    ticket = ticket.number,
                    error = format!("{error:#}"),
                    "a ticket cannot return to Open for its agreed date"
                ),
            }
        }
    }
}

/// When the tickets that hold the version `version` of an SLA, or none, return on `day`: as that
/// day's coverage starts, of the default SLA as it reads now where they hold none; and as the day
/// itself does when there is no coverage that day or no SLA.
async fn start_of(
    db: &PgPool,
    day: Date,
    time_zone: &TimeZone,
    version: Option<Uuid>,
) -> Result<OffsetDateTime> {
    let mut db = db.acquire().await?;
    let content = match version {
        Some(version) => crate::slas::contents(&mut db, &[version])
            .await?
            .remove(&version),
        None => crate::slas::default_now(&mut db)
            .await?
            .map(|(_, content)| content),
    };
    let coverage = match content {
        Some(content) => {
            let settings = crate::slas::stored_settings(&mut *db).await??;
            content.calculator(&settings)?.coverage_starts(day)?
        }
        None => None,
    };
    Ok(match coverage {
        Some(start) => start,
        None => time_zone.start_of(day)?,
    })
}

/// Returns `ticket` to Open, unless it changed since it was read: one that left Waiting stays where
/// it is, and one that waits for something else, for another day or under another SLA is looked at
/// again the next time. So is one that another change holds, which is not waited for: a change that
/// never ended would keep all the others waiting. Whether it returned.
async fn return_one(db: &PgPool, clock: &Clock, ticket: &Agreed) -> Result<bool> {
    let mut tx = db.begin().await?;
    // Locks the ticket, so that what is read next is what is changed.
    let taken: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM tickets WHERE id = $1 FOR UPDATE SKIP LOCKED")
            .bind(ticket.id)
            .fetch_optional(&mut *tx)
            .await?;
    if taken.is_none() {
        return Ok(false);
    }
    let at = ticket_history::instant_on(&mut tx, ticket.id, clock).await?;
    let still_waits: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM tickets
                        WHERE id = $1 AND state = 'waiting' AND waiting_reason = $2
                          AND agreed_date = $3 AND sla_version_id IS NOT DISTINCT FROM $4)",
    )
    .bind(ticket.id)
    .bind(WaitingReason::AgreedIntervention)
    .bind(ticket.date)
    .bind(ticket.version)
    .fetch_one(&mut *tx)
    .await?;
    if !still_waits {
        return Ok(false);
    }
    let (to, by) = (NewState::Open, Changer::Product);
    change_state(&mut tx, ticket.id, to, by, Written::Nothing, at).await?;
    tx.commit().await?;
    Ok(true)
}
