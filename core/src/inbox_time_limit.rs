//! The inbox time limit (docs/domain-rules.md, "SLAs"; ADR 0019): the time within which a message
//! waiting in the inbox should be sorted, one for the installation and part of no SLA. It counts
//! from when the message arrived, in the coverage of the default SLA, and by the clock while no SLA
//! exists.
//!
//! Where a message stands is worked out whenever the inbox is read, or the statistics that count the late
//! ones, from the limit, the default SLA and the settings as they are then, and no job has to run. Only
//! as a message leaves the inbox is kept by when it should have been sorted (`triage`), so that what the
//! statistics say of it from then on does not change with the limit. That a limit cannot be counted, as in
//! the coverage of a default SLA with no hours on any day, never keeps anyone from reading the inbox or
//! sorting a message: its messages are then without it.

use serde::Serialize;
use sqlx::{PgConnection, PgExecutor, PgPool};
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;

use crate::error::{Result, rule};
use crate::slas::{Amount, Unit};
use crate::ticket_deadlines::{CountedBy, is_at_risk};
use crate::working_time::{Counting, Coverage};

/// The longest limit, 720 hours: a bound on the days each reading of the inbox counts through for
/// every message in it.
const MAX_LIMIT: Duration = Duration::hours(720);

/// Where a message waiting in the inbox stands by the inbox time limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
#[schema(as = InboxTimeLimitState)]
pub enum State {
    /// Within the limit, and not near it.
    InTime,
    /// Within the limit, with less of it left than the installation's standard threshold for a
    /// ticket at risk.
    Near,
    /// The instant it should have been sorted by has passed.
    Past,
}

/// By when a message waiting in the inbox should be sorted, and where it stands as it is read.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
#[schema(as = InboxMessageTimeLimit)]
pub struct Standing {
    /// When the limit is used up, counted from when the message arrived.
    #[serde(with = "time::serde::rfc3339")]
    pub due_at: OffsetDateTime,
    pub state: State,
    /// How much of the limit is left, in seconds, counted as the limit is: in the coverage of the
    /// default SLA, or by the clock. Once past, by how much, as a negative number; 0 while none of
    /// the coverage has gone by since.
    pub seconds_left: i64,
}

/// The inbox time limit; none when the help desk has set none.
pub async fn limit(db: &PgPool) -> Result<Option<Amount>> {
    Ok(stored(db).await?.0)
}

/// The limit, and the standard threshold under which a message is near it, in hundredths.
async fn stored(db: impl PgExecutor<'_>) -> sqlx::Result<(Option<Amount>, i16)> {
    let (amount, unit, near_below_percent): (Option<i32>, Option<Unit>, i16) = sqlx::query_as(
        "SELECT inbox_time_limit_amount, inbox_time_limit_unit, at_risk_below_percent
         FROM installation_settings",
    )
    .fetch_one(db)
    .await?;
    Ok((amount.zip(unit).map(Amount::of), near_below_percent))
}

/// Sets the inbox time limit, or takes it away with none. One that cannot be counted from `now` is
/// refused with the calculator's sentence, as a time of an SLA is.
pub async fn set_limit(db: &PgPool, limit: Option<Amount>, now: OffsetDateTime) -> Result<()> {
    if let Some(limit) = limit {
        if limit.unit == Unit::WorkingDays {
            return rule("the inbox time limit is in minutes or in hours, not in working days");
        }
        if limit.amount < 1 {
            return rule(
                "the inbox time limit must be at least 1: give null in its place for no limit",
            );
        }
        if working_time(limit).is_ok_and(|time| time > MAX_LIMIT) {
            return rule("the inbox time limit is at most 720 hours, which is 43,200 minutes");
        }
        let counted_by = counted_by(&mut *db.acquire().await?).await??;
        let counted = working_time(limit).and_then(|time| counted_by.ends_at(now, time));
        if let Err(no_answer) = counted {
            let hours = match counted_by {
                CountedBy::TheClock => "",
                CountedBy::ACoverage(_) => " in the hours of the default SLA",
            };
            return rule(format!(
                "the inbox time limit cannot be counted{hours}: {no_answer}"
            ));
        }
    }
    sqlx::query(
        "UPDATE installation_settings SET inbox_time_limit_amount = $1, inbox_time_limit_unit = $2",
    )
    .bind(limit.map(|limit| limit.amount))
    .bind(limit.map(|limit| limit.unit))
    .execute(db)
    .await?;
    Ok(())
}

/// The working time `limit` comes to, which in minutes and hours is the same in every coverage.
fn working_time(limit: Amount) -> std::result::Result<Duration, String> {
    limit
        .working_time(&Coverage::default(), Counting::AtAllHours)
        .map_err(|e| e.to_string())
}

/// What the limit counts by now: the coverage of the default SLA, or the clock while no SLA exists.
/// The error of the database is apart from that of a coverage the core cannot count in, as with a
/// time zone it does not know, for who goes on without the limit.
async fn counted_by(db: &mut PgConnection) -> sqlx::Result<Result<CountedBy>> {
    let Some((_, content)) = crate::slas::default_now(db).await? else {
        return Ok(Ok(CountedBy::TheClock));
    };
    Ok(crate::slas::stored_settings(db)
        .await?
        .and_then(|settings| content.calculator(&settings))
        .map(CountedBy::the_coverage_of))
}

/// The limit with what it counts by, to say where messages stand.
pub struct Counted {
    working_time: Duration,
    by: CountedBy,
    near_below_percent: i16,
}

/// The limit as it counts now; none when none is set, or when it cannot be counted.
pub async fn counted(db: &mut PgConnection) -> sqlx::Result<Option<Counted>> {
    let (Some(limit), near_below_percent) = stored(&mut *db).await? else {
        return Ok(None);
    };
    let Ok(by) = counted_by(db).await? else {
        return Ok(None);
    };
    Ok(working_time(limit).ok().map(|working_time| Counted {
        working_time,
        by,
        near_below_percent,
    }))
}

/// Whether a limit can be counted now: not in the coverage of a default SLA with no hours on any
/// day, nor while the core does not know the installation's country or time zone.
pub async fn can_be_counted(db: &PgPool, now: OffsetDateTime) -> Result<bool> {
    let counted_by = counted_by(&mut *db.acquire().await?).await?;
    Ok(counted_by.is_ok_and(|by| by.ends_at(now, Duration::MINUTE).is_ok()))
}

impl Counted {
    /// By when a message that arrived at `arrived_at` should be sorted; none when it cannot be counted.
    pub fn due_at(&self, arrived_at: OffsetDateTime) -> Option<OffsetDateTime> {
        self.by.ends_at(arrived_at, self.working_time).ok()
    }

    /// Where a message that arrived at `arrived_at` stands at `now`; none when it cannot be counted.
    pub fn standing(&self, arrived_at: OffsetDateTime, now: OffsetDateTime) -> Option<Standing> {
        let due_at = self.due_at(arrived_at)?;
        let (state, left) = if now > due_at {
            (State::Past, -self.by.between(due_at, now).ok()?)
        } else {
            self.not_past(due_at, now)?
        };
        Some(Standing {
            due_at,
            state,
            seconds_left: left.whole_seconds(),
        })
    }

    /// How many of the messages that arrived at these instants are near the limit at `now`, and how many
    /// past it.
    pub fn near_and_past(&self, arrived: &[OffsetDateTime], now: OffsetDateTime) -> (usize, usize) {
        let mut count = (0, 0);
        for state in arrived.iter().filter_map(|at| self.state(*at, now)) {
            match state {
                State::InTime => {}
                State::Near => count.0 += 1,
                State::Past => count.1 += 1,
            }
        }
        count
    }

    /// The state alone of `standing`, for counting messages: by how much one is past the limit is
    /// not worked out, which takes the longer the more days have gone by since.
    fn state(&self, arrived_at: OffsetDateTime, now: OffsetDateTime) -> Option<State> {
        let due_at = self.due_at(arrived_at)?;
        if now > due_at {
            return Some(State::Past);
        }
        self.not_past(due_at, now).map(|(state, _)| state)
    }

    /// Whether a message due at `due_at`, not before `now`, is near the limit, and what is left of it.
    fn not_past(&self, due_at: OffsetDateTime, now: OffsetDateTime) -> Option<(State, Duration)> {
        let left = self.by.between(now, due_at).ok()?;
        let given = self.working_time.whole_seconds();
        let near = is_at_risk(left, given, self.near_below_percent);
        Some((if near { State::Near } else { State::InTime }, left))
    }
}
