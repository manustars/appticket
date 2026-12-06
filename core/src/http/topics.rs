//! The list of topics (ADR 0016): every agent reads it; adding and renaming topics needs the
//! permission to manage topics and access to all customers, as the list belongs to the whole help
//! desk.

use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::{ApiError, AppState, Problem};
use crate::auth::SignedIn;
use crate::roles::Permission;
use crate::sentences::PerLanguage;
use crate::topics::{self, Topic, TopicNames};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_topics, create_topic))
        .routes(routes!(rename_topic))
}

#[derive(Serialize, ToSchema)]
pub struct Created {
    id: Uuid,
}

/// The whole list of topics as a tree, each level by English name, retired topics included.
#[utoipa::path(get, path = "/api/topics", tag = "topics",
    responses((status = OK, body = Vec<Topic>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_topics(
    State(state): State<AppState>,
    _agent: SignedIn,
) -> Result<Json<Vec<Topic>>, ApiError> {
    Ok(Json(topics::list(&state.db).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct NewTopic {
    /// The topic to add it under; none to add it at the top of the list.
    #[serde(default)]
    parent_id: Option<Uuid>,
    /// Its name in each language of the product, `{"en": "...", "it": "..."}`, each required.
    names: PerLanguage,
}

/// Adds a topic at the top of the list or under another, at most three levels deep. Topics under
/// the same parent, or at the top, have different names in each language, ignoring case.
#[utoipa::path(post, path = "/api/topics", tag = "topics", request_body = NewTopic,
    responses((status = CREATED, body = Created), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn create_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(topic): Json<NewTopic>,
) -> Result<(StatusCode, Json<Created>), ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    let id = topics::create(&state.db, topic.parent_id, &topic.names).await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

/// Renames a topic, in one language or more: the names given replace its names, one in each
/// language of the product.
#[utoipa::path(put, path = "/api/topics/{id}/names", tag = "topics",
    params(("id" = Uuid, Path, description = "The topic")), request_body = TopicNames,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn rename_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(topic): Json<TopicNames>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    topics::rename(&state.db, id, &topic.names).await?;
    Ok(StatusCode::NO_CONTENT)
}
