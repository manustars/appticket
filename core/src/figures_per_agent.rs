//! Figures per agent: whether the statistics that single out an agent are on, and the record of each
//! time they were turned on or off (docs/domain-rules.md, "Statistics"; ADR 0021).
//!
//! The last time in the record says whether they are on: nothing else is kept of it, so that they
//! are never on without a record of who turned them on.

use serde::Serialize;
use sqlx::{PgExecutor, PgPool};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::advisory_locks::{FIGURES_PER_AGENT, take_the_turn};
use crate::clock::Clock;
use crate::error::{Result, rule};

/// What only an agent with access to all customers can do, as its refusal says it.
pub const SWITCH: &str = "turn figures per agent on or off";

/// Whether figures per agent are on, as every agent reads it.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct FiguresPerAgent {
    /// Off until the help desk turns them on; while off no agent gets any, whatever their role.
    pub on: bool,
    /// Since when they are on; empty while they are off.
    #[serde(with = "time::serde::rfc3339::option")]
    pub since: Option<OffsetDateTime>,
}

/// Whether figures per agent are on, and since when.
pub async fn state(db: impl PgExecutor<'_>) -> Result<FiguresPerAgent> {
    let last: Option<(bool, OffsetDateTime)> = sqlx::query_as(
        "SELECT turned_on, at FROM figures_per_agent_switches ORDER BY place DESC LIMIT 1",
    )
    .fetch_optional(db)
    .await?;
    let since = last.and_then(|(on, at)| on.then_some(at));
    Ok(FiguresPerAgent {
        on: since.is_some(),
        since,
    })
}

/// One time figures per agent were turned on or off.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct FiguresPerAgentRecordEntry {
    /// Whether they were turned on, or off.
    pub on: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub at: OffsetDateTime,
    pub agent_id: Uuid,
    /// The name of the agent who did it, as it is now, also when they are deactivated.
    pub agent_name: String,
}

/// Every time figures per agent were turned on or off, the latest first.
pub async fn record(db: &PgPool) -> Result<Vec<FiguresPerAgentRecordEntry>> {
    Ok(sqlx::query_as(
        r#"SELECT s.turned_on AS "on", s.at, s.agent_id, a.name AS agent_name
           FROM figures_per_agent_switches s JOIN agents a ON a.id = s.agent_id
           ORDER BY s.place DESC"#,
    )
    .fetch_all(db)
    .await?)
}

/// Turns figures per agent on, which needs the acknowledgement, or off, and records that `agent` did
/// it now. Where they are so already nothing changes and nothing is recorded: the record says who
/// did turn them on, not who asked for it after. The caller checks the agent's role and access.
pub async fn switch(
    db: &PgPool,
    clock: &Clock,
    agent: Uuid,
    on: bool,
    acknowledged: bool,
) -> Result<()> {
    if on && !acknowledged {
        return rule(
            "turning figures per agent on needs acknowledged to be true: it says that you know \
             that laws on monitoring workers may apply and that the help desk must check its own \
             obligations",
        );
    }
    let mut tx = db.begin().await?;
    // Whether they are active and their access, as they are now: the record names no one who was
    // deactivated or narrowed meanwhile. What their role allows is as the request found it.
    crate::agents::lock_signed_in(&mut tx, agent)
        .await?
        .require_all(SWITCH)?;
    take_the_turn(&mut tx, FIGURES_PER_AGENT).await?;
    if state(&mut *tx).await?.on != on {
        // Never before the last one, also when the server's clock was corrected back since.
        sqlx::query(
            "INSERT INTO figures_per_agent_switches (turned_on, at, agent_id)
             SELECT $1, greatest($2, (SELECT max(at) FROM figures_per_agent_switches)), $3",
        )
        .bind(on)
        .bind(clock.now())
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
