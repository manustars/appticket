//! The figures that single out an agent (docs/domain-rules.md, "Statistics"; ADR 0021): who may see
//! whose, the agents the page can be filtered on and the tickets of each on the Team tab. There are none
//! while figures per agent are off, and nothing here orders agents but their names.

use std::collections::HashMap;

use serde::Serialize;
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use super::{Filters, Reader, Span, one_moment};
use crate::error::{Result, rule};
use crate::figures_per_agent::{self, FiguresPerAgent};
use crate::roles::Permission;
// `ticket_counts!` expands to it.
use crate::topics::topic_or_under;

impl Reader<'_> {
    /// Whether they see the figures of the other agents too, while figures per agent are on.
    fn sees_others(self) -> bool {
        self.grant.has(Permission::ViewFiguresOfOtherAgents)
    }
}

/// Refuses a filter on an agent whose figures `reader` may not see: any while figures per agent are
/// off, and any but themself without the permission. The refusal is the same whoever is asked for,
/// also an agent that does not exist.
pub(super) fn may_filter_on(
    reader: Reader<'_>,
    asked: Option<Uuid>,
    figures: FiguresPerAgent,
) -> Result<()> {
    match asked {
        None => Ok(()),
        Some(_) if !figures.on => rule(
            "figures per agent are off, so the statistics are not filtered by agent: take that \
             filter off",
        ),
        Some(agent) if agent == reader.agent => Ok(()),
        Some(_) => reader.grant.require(Permission::ViewFiguresOfOtherAgents),
    }
}

/// An agent the statistics can be filtered on.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = StatisticsAgent)]
pub struct AgentToFilterOn {
    id: Uuid,
    name: String,
    /// Whether they were deactivated: the closed tickets they had stay theirs.
    deactivated: bool,
}

/// The agents `reader` can filter the statistics on, by name: none while figures per agent are off;
/// themself; and with the permission every agent who is not deactivated, and of those who are the ones
/// a ticket within the customer access is assigned to, which names them already.
pub async fn agents_to_filter_on(db: &PgPool, reader: Reader<'_>) -> Result<Vec<AgentToFilterOn>> {
    let mut tx = one_moment(db).await?;
    if !figures_per_agent::state(&mut *tx).await?.on {
        return Ok(Vec::new());
    }
    let agents = sqlx::query_as(
        "SELECT a.id, a.name, a.deactivated_at IS NOT NULL AS deactivated FROM agents a
         WHERE a.id = $2
            OR $3 AND (a.deactivated_at IS NULL
                       OR a.id IN (SELECT t.assignee_id FROM tickets t
                                   WHERE $1::uuid[] IS NULL OR t.customer_id = ANY($1)))
         ORDER BY lower(a.name), a.id",
    )
    .bind(reader.access.narrowing())
    .bind(reader.agent)
    .bind(reader.sees_others())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(agents)
}

/// The tickets by the agent they are assigned to now.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsLoadByAgent)]
pub struct LoadByAgent {
    /// By name, never by a figure: the agent who reads alone or, with the permission to see the figures
    /// of other agents, every agent who is not deactivated, also with no ticket, and the deactivated ones
    /// with a ticket counted here. Only the one the figures are filtered on, when they are.
    agents: Vec<LoadOfAgent>,
    /// The tickets assigned to nobody. Null without that permission, and when the figures are filtered
    /// on an agent.
    unassigned: Option<Load>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = StatisticsLoadOfAgent)]
pub struct LoadOfAgent {
    id: Uuid,
    name: String,
    deactivated: bool,
    #[serde(flatten)]
    load: Load,
}

/// How many tickets are assigned to an agent, or to nobody: numbers of tickets and no time.
#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = StatisticsLoad)]
pub struct Load {
    /// Open or waiting when the figures are read, whatever the period.
    open_now: i64,
    /// Those of them that wait for the help desk, which are the open ones.
    waiting_for_help_desk: i64,
    /// Those of them that are waiting, whatever the reason.
    waiting: i64,
    /// In the period, as the Overview counts them.
    resolved: i64,
}

/// The tickets of each agent that `reader` may see, in the caller's transaction; none while figures per
/// agent are off, as `span` says.
pub(super) async fn load_by_agent(
    db: &mut PgConnection,
    reader: Reader<'_>,
    filters: Filters,
    span: &Span,
) -> Result<Option<LoadByAgent>> {
    if !span.covered.figures_per_agent.on {
        return Ok(None);
    }
    // Without the permission one's own tickets are counted as with the page filtered on oneself.
    let filters = Filters {
        agent: filters
            .agent
            .or((!reader.sees_others()).then_some(reader.agent)),
        ..filters
    };

    #[derive(sqlx::FromRow)]
    struct Row {
        assignee_id: Option<Uuid>,
        #[sqlx(flatten)]
        load: Load,
    }
    let query = sqlx::query_as(concat!(
        "WITH counted AS (
             SELECT t.assignee_id, count(*) AS open_now,
                    count(*) FILTER (WHERE t.state = 'open') AS waiting_for_help_desk,
                    count(*) FILTER (WHERE t.state = 'waiting') AS waiting, 0 AS resolved
             FROM tickets t
             WHERE ",
        still_open!("t.state"),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.assignee_id
             UNION ALL
             SELECT t.assignee_id, 0, 0, 0, count(*)
             FROM ticket_history h JOIN tickets t ON t.id = h.ticket_id
             WHERE h.changed_at >= $7 AND h.changed_at < $8 AND ",
        solution_stands!(),
        " AND ",
        ticket_counts!(),
        " GROUP BY t.assignee_id
         )
         SELECT assignee_id, sum(open_now)::bigint AS open_now,
                sum(waiting_for_help_desk)::bigint AS waiting_for_help_desk,
                sum(waiting)::bigint AS waiting, sum(resolved)::bigint AS resolved
         FROM counted GROUP BY assignee_id"
    ));
    let rows: Vec<Row> = counting!(query, reader.access, filters)
        .bind(span.starts[0])
        .bind(span.end)
        .fetch_all(&mut *db)
        .await?;
    let loads: HashMap<Option<Uuid>, Load> = rows
        .into_iter()
        .map(|row| (row.assignee_id, row.load))
        .collect();
    let load_of = |assignee: Option<Uuid>| loads.get(&assignee).copied().unwrap_or_default();

    let with_a_ticket: Vec<Uuid> = loads.keys().copied().flatten().collect();
    let agents: Vec<AgentToFilterOn> = sqlx::query_as(
        "SELECT a.id, a.name, a.deactivated_at IS NOT NULL AS deactivated FROM agents a
         WHERE ($1::uuid IS NULL OR a.id = $1)
           AND (a.deactivated_at IS NULL OR a.id = ANY($2))
         ORDER BY lower(a.name), a.id",
    )
    .bind(filters.agent)
    .bind(with_a_ticket)
    .fetch_all(db)
    .await?;
    Ok(Some(LoadByAgent {
        agents: agents
            .into_iter()
            .map(|agent| LoadOfAgent {
                load: load_of(Some(agent.id)),
                id: agent.id,
                name: agent.name,
                deactivated: agent.deactivated,
            })
            .collect(),
        unassigned: filters.agent.is_none().then(|| load_of(None)),
    }))
}
