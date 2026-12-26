//! Figures per agent (ADR 0021): whether they are on, which every agent reads, turning them on and
//! off, and the record of who did, for those who manage roles and have access to all customers.

use axum::{Json, extract::State, http::StatusCode};
use serde::Deserialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{ApiError, AppState, Problem};
use crate::auth::SignedIn;
use crate::figures_per_agent::{self, FiguresPerAgent, FiguresPerAgentRecordEntry};
use crate::roles::Permission;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(figures_per_agent, switch_figures_per_agent))
        .routes(routes!(figures_per_agent_record))
}

/// Whether figures per agent, the statistics that single out an agent, are on, and since when. They
/// are off after installing and after upgrading.
#[utoipa::path(get, path = "/api/figures-per-agent", tag = "statistics",
    responses((status = OK, body = FiguresPerAgent), (status = UNAUTHORIZED, body = Problem)))]
async fn figures_per_agent(
    State(state): State<AppState>,
    _agent: SignedIn,
) -> Result<Json<FiguresPerAgent>, ApiError> {
    Ok(Json(figures_per_agent::state(&state.db).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct SwitchFiguresPerAgent {
    /// Whether to turn them on, or off.
    on: bool,
    /// True to turn them on: the agent knows that figures per agent let single people be followed,
    /// that laws on monitoring workers may apply, and that the help desk must check its own
    /// obligations, which the product cannot do for it. Not needed to turn them off.
    #[serde(default)]
    acknowledged: bool,
}

/// Turns figures per agent on or off, and records who did it and when. It needs the permission to
/// manage roles and access to all customers, and turning them on the acknowledgement. Where they are
/// so already nothing changes and nothing is recorded.
#[utoipa::path(put, path = "/api/figures-per-agent", tag = "statistics",
    request_body = SwitchFiguresPerAgent,
    responses((status = NO_CONTENT), (status = CONFLICT, body = Problem),
        (status = FORBIDDEN, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn switch_figures_per_agent(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(SwitchFiguresPerAgent { on, acknowledged }): Json<SwitchFiguresPerAgent>,
) -> Result<StatusCode, ApiError> {
    agent
        .customer_access
        .require_all(figures_per_agent::SWITCH)?;
    agent.grant.require(Permission::ManageRoles)?;
    figures_per_agent::switch(&state.db, &state.clock, agent.id, on, acknowledged).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every time figures per agent were turned on or off, with who did it and when, the latest first,
/// for the agents who can turn them on. Nobody changes or deletes it.
#[utoipa::path(get, path = "/api/figures-per-agent/record", tag = "statistics",
    responses((status = OK, body = Vec<FiguresPerAgentRecordEntry>), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn figures_per_agent_record(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Vec<FiguresPerAgentRecordEntry>>, ApiError> {
    agent
        .customer_access
        .require_all("read the record of figures per agent")?;
    agent.grant.require(Permission::ManageRoles)?;
    Ok(Json(figures_per_agent::record(&state.db).await?))
}
