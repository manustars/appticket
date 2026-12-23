//! Lists the UI needs to fill its choices: agents to filter tickets by, customers to open tickets
//! for.

use axum::{Json, extract::State};
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::{ApiError, AppState, Problem};
use crate::auth::SignedIn;
use crate::customers::CustomerEntry;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_agents))
        .routes(routes!(list_customers))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AgentEntry {
    id: Uuid,
    name: String,
    email: String,
}

/// Agents who are not deactivated, by name, whatever their customer access: those the ticket list
/// can be filtered by. A ticket's choice of assignee is its own list of assignable agents.
#[utoipa::path(get, path = "/api/agents", tag = "directory",
    responses((status = OK, body = Vec<AgentEntry>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_agents(
    State(state): State<AppState>,
    _agent: SignedIn,
) -> Result<Json<Vec<AgentEntry>>, ApiError> {
    Ok(Json(
        sqlx::query_as(
            "SELECT id, name, email FROM agents WHERE deactivated_at IS NULL ORDER BY name",
        )
        .fetch_all(&state.db)
        .await?,
    ))
}

/// Customers within the agent's customer access that can get new tickets (offboarded ones are
/// left out), by name.
#[utoipa::path(get, path = "/api/customers", tag = "directory",
    responses((status = OK, body = Vec<CustomerEntry>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_customers(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Vec<CustomerEntry>>, ApiError> {
    Ok(Json(
        crate::customers::getting_tickets(&state.db, &agent.customer_access).await?,
    ))
}
