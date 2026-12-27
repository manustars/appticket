//! The automatic return to Open (docs/domain-rules.md, "Tickets"; ADR 0020): a ticket waiting for
//! an intervention agreed for a date returns to Open on that day, as the coverage of its SLA starts,
//! so that it is among those to act on when the day's work does. Nobody makes the change: the
//! history, and the add-ons told of it, say that the product did.

use std::collections::HashMap;
use std::time::Duration;

use sqlx::{PgConnection, PgPool};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

use crate::clock::Clock;
use crate::error::Result;
use crate::ticket_history::{self, Changer};
use crate::tickets::change_state;
use crate::waiting::{NewState, WaitingReason};
use crate::working_time::TimeZone;

/// How many tickets are read at a time; in tests so few that they read several pages.
const PAGE: i64 = if cfg!(test) { 2 } else { 200 };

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
/// which the log names, keeps no other waiting; how many returned. Several runs can overlap, as those
/// of two replicas of the core do: each ticket returns once.
///
/// Without a time zone the core knows no day can be told to have come: nothing returns until one is
/// set.
pub async fn return_due(db: &PgPool, clock: &Clock) -> Result<usize> {
    let now = clock.now();
    let time_zone = crate::slas::installation_time_zone(db).await?;
    let today = time_zone.day_at(now)?;
    // When today's tickets return, by the version of an SLA they hold.
    let mut starts: HashMap<Option<Uuid>, OffsetDateTime> = HashMap::new();
    let mut returned = 0;
    // From one page to the next also past the tickets that are left as they are.
    let mut after = 0;
    loop {
        // Only an intervention agreed for a date has one.
        let page: Vec<Agreed> = sqlx::query_as(
            "SELECT id, number, agreed_date AS date, sla_version_id AS version FROM tickets
             WHERE agreed_date <= $1 AND number > $2 ORDER BY number LIMIT $3",
        )
        .bind(today)
        .bind(after)
        .bind(PAGE)
        .fetch_all(db)
        .await?;
        let Some(last) = page.last() else {
            return Ok(returned);
        };
        after = last.number;
        for ticket in &page {
            if ticket.date == today {
                let start = match starts.get(&ticket.version) {
                    Some(start) => *start,
                    None => {
                        let start = start_of(db, today, &time_zone, ticket.version).await?;
                        *starts.entry(ticket.version).or_insert(start)
                    }
                };
                if now < start {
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
/// day's coverage starts, of the default SLA where they hold none; and as the day itself does when
/// there is no coverage that day or no SLA. So too, with a warning in the log, when the coverage
/// cannot be counted under the installation's settings: a ticket that returns early is seen, one
/// that does not return is not.
async fn start_of(
    db: &PgPool,
    day: Date,
    time_zone: &TimeZone,
    version: Option<Uuid>,
) -> Result<OffsetDateTime> {
    let mut db = db.acquire().await?;
    let coverage = match coverage_starts(&mut db, day, version).await? {
        Ok(start) => start,
        Err(why) => {
            tracing::warn!(
                sla_version = version.map(tracing::field::display),
                why,
                "the coverage of an SLA cannot be counted: the tickets waiting for today return to \
                 Open as the day starts"
            );
            None
        }
    };
    Ok(match coverage {
        Some(start) => start,
        None => time_zone.start_of(day)?,
    })
}

/// When the coverage of `day` starts under the version `version` of an SLA, or under the default SLA
/// as it reads now; none without coverage that day, or without an SLA. The error inside is why it
/// cannot be told.
async fn coverage_starts(
    db: &mut PgConnection,
    day: Date,
    version: Option<Uuid>,
) -> sqlx::Result<std::result::Result<Option<OffsetDateTime>, String>> {
    let content = match version {
        Some(version) => crate::slas::contents(db, &[version])
            .await?
            .remove(&version),
        None => crate::slas::default_now(db)
            .await?
            .map(|(_, content)| content),
    };
    let Some(content) = content else {
        return Ok(Ok(None));
    };
    Ok(crate::slas::stored_settings(db)
        .await?
        .and_then(|settings| Ok(content.calculator(&settings)?.coverage_starts(day)?))
        .map_err(|e| e.to_string()))
}

/// Returns `ticket` to Open, unless it changed since it was read: one that left Waiting stays where
/// it is, and one that waits for something else, for another day or under another SLA is looked at
/// again the next time. Whether it returned.
async fn return_one(db: &PgPool, clock: &Clock, ticket: &Agreed) -> Result<bool> {
    let mut tx = db.begin().await?;
    // Locks the ticket, so that what is read next is what is changed.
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
    change_state(&mut tx, ticket.id, NewState::Open, Changer::Product, at).await?;
    tx.commit().await?;
    Ok(true)
}
