//! Remote access (ADR 0014): agents open a view of an asset through the add-on that offers it.

use axum::{
    Json,
    extract::{Path, State},
    http::{StatusCode, header},
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::{ApiError, AppState, Problem};
use crate::auth::SignedIn;
use crate::remote_access::{self, Opening, View};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(open))
}

#[derive(Deserialize, ToSchema)]
pub struct RemoteAccessRequest {
    /// The add-on to open it through, which offers the view in its live details: the asset's
    /// source or an add-on linked to it.
    addon: String,
    view: View,
    /// The ticket it is opened from, which links the asset: the remote session shows in its
    /// history.
    #[serde(default)]
    ticket_number: Option<i64>,
}

/// A link to open in a window of its own, at once: it is shown nowhere and kept nowhere.
#[derive(Serialize, ToSchema)]
pub struct RemoteAccessLink {
    url: String,
    /// When the link ends, and with it the remote session.
    #[serde(with = "time::serde::rfc3339")]
    ends_at: OffsetDateTime,
}

/// Opens a view of an asset through the add-on that offers it: the core checks that the agent's
/// role controls assets remotely and that the asset's customer is within the agent's customer
/// access (not found otherwise), that the asset is active and the add-on switched on and offering
/// the view on a device it can reach now; it records the remote session, then asks the add-on for
/// a link. Every refusal of an asset that exists is recorded with its reason, the add-on's too.
/// The answer is not to be cached nor shown: the browser goes to the link in a window of its own.
#[utoipa::path(post, path = "/api/assets/{id}/remote-sessions", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset")),
    request_body = RemoteAccessRequest,
    responses((status = CREATED, body = RemoteAccessLink), (status = FORBIDDEN, body = Problem),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn open(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(request): Json<RemoteAccessRequest>,
) -> Result<
    (
        StatusCode,
        [(header::HeaderName, &'static str); 1],
        Json<RemoteAccessLink>,
    ),
    ApiError,
> {
    let link = remote_access::open(
        &state.db,
        &state.addon_client,
        &Opening {
            agent: agent.id,
            agent_name: &agent.name,
            grant: &agent.grant,
            access: &agent.customer_access,
            asset: id,
            addon: request.addon.trim(),
            view: request.view,
            ticket: request.ticket_number,
        },
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(RemoteAccessLink {
            url: link.url,
            ends_at: link.ends_at,
        }),
    ))
}
