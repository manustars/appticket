//! The list of topics (ADR 0016): every agent reads it; adding, renaming, moving, marking for
//! requesters, retiring and bringing back topics needs the permission to manage topics and access
//! to all customers, as the list belongs to the whole help desk.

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
        .routes(routes!(move_topic))
        .routes(routes!(mark_topic_for_requesters))
        .routes(routes!(retire_topic))
        .routes(routes!(bring_topic_back))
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

#[derive(Deserialize, ToSchema)]
pub struct TopicParent {
    /// The topic to put it under; null for the top of the list. Required, so that a body that
    /// forgets it moves nothing.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true)]
    parent_id: Option<Uuid>,
}

/// Puts a topic under another or at the top of the list, with the topics under it, keeping its
/// tickets: at most three levels deep counting the topics under it, never under itself or a topic
/// under it, never under a retired topic unless it is retired too, and with names its new siblings
/// do not have. A retired topic moves and stays retired.
#[utoipa::path(put, path = "/api/topics/{id}/parent", tag = "topics",
    params(("id" = Uuid, Path, description = "The topic")), request_body = TopicParent,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn move_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(place): Json<TopicParent>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    topics::move_to(&state.db, id, place.parent_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct TopicForRequesters {
    /// Whether requesters may choose it in the portal; a topic hidden from them hides the topics
    /// under it, whatever their own mark.
    seen_by_requesters: bool,
}

/// Marks a topic as seen by requesters or not. The topics under it keep their own mark, which
/// counts again once it is seen.
#[utoipa::path(put, path = "/api/topics/{id}/seen-by-requesters", tag = "topics",
    params(("id" = Uuid, Path, description = "The topic")), request_body = TopicForRequesters,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn mark_topic_for_requesters(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(mark): Json<TopicForRequesters>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    topics::set_seen_by_requesters(&state.db, id, mark.seen_by_requesters).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Retires a topic and the topics under it: they stay on the tickets that have them and are given
/// to no other. Nothing is deleted.
#[utoipa::path(post, path = "/api/topics/{id}/retire", tag = "topics",
    params(("id" = Uuid, Path, description = "The topic")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn retire_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    topics::retire(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Brings a retired topic back where it was, only under a topic that is not retired or at the top;
/// the topics under it stay retired.
#[utoipa::path(post, path = "/api/topics/{id}/bring-back", tag = "topics",
    params(("id" = Uuid, Path, description = "The topic")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn bring_topic_back(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage topics")?;
    agent.grant.require(Permission::ManageTopics)?;
    topics::bring_back(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
