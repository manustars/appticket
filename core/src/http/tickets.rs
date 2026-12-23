use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::directory::AgentEntry;
use super::{ApiError, AppState, Problem, optional_id};
use crate::auth::SignedIn;
use crate::catalog;
use crate::requesters::SiteRef;
use crate::roles::Permission;
use crate::tickets::{self, Moved, Priority, RequesterMove, TicketDetail, TicketState};
use crate::topics::{self, TicketTopic};

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_tickets, open_ticket))
        .routes(routes!(get_ticket))
        .routes(routes!(add_note))
        .routes(routes!(reply))
        .routes(routes!(set_state))
        .routes(routes!(set_priority))
        .routes(routes!(set_topic))
        .routes(routes!(get_draft, save_draft))
        .routes(routes!(accept_proposal))
        .routes(routes!(discard_proposal))
        .routes(routes!(set_assignee))
        .routes(routes!(assignable_agents))
        .routes(routes!(move_ticket))
        .routes(routes!(set_parent, clear_parent))
        .routes(routes!(resolve_children))
        .routes(routes!(announce))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct TicketSummary {
    id: Uuid,
    /// The number agents and requesters see.
    number: i64,
    title: String,
    state: TicketState,
    priority: Priority,
    #[serde(skip)]
    topic_id: Option<Uuid>,
    /// What the ticket is about, from the list of topics; none until an agent gives it one.
    #[sqlx(skip)]
    topic: Option<TicketTopic>,
    customer_name: String,
    /// The address a reply goes to: the one the requester last wrote from on the ticket, else the
    /// one an agent last picked there, else the first they registered.
    requester_email: Option<String>,
    /// The ticket's requester has left their customer.
    requester_departed: bool,
    assignee_name: Option<String>,
    /// The sites the ticket is at: those of the assets it links, else its requester's; a closed
    /// ticket stays at the sites it was at when it was closed. By name.
    #[sqlx(skip)]
    sites: Vec<SiteRef>,
    #[serde(with = "time::serde::rfc3339")]
    updated_at: OffsetDateTime,
}

/// Which tickets to list. Every filter is optional; together they all apply.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct TicketFilter {
    /// Comma-separated states, e.g. `open,waiting`.
    state: Option<String>,
    /// `me` (the signed-in agent), `none` (unassigned) or an agent's id.
    assignee: Option<String>,
    /// A customer's id.
    customer: Option<String>,
    /// A requester's id.
    requester: Option<String>,
    /// A site's id, retired ones included: the tickets at that site.
    site: Option<String>,
    /// An asset's id, retired ones included: the tickets linking that asset.
    asset: Option<String>,
    /// A topic's id, retired ones included: the tickets that have that topic or any topic under it.
    topic: Option<String>,
    /// Text found in the title, any of the requester's addresses or the customer's name; `#12` or
    /// `12` also finds ticket 12.
    q: Option<String>,
}

/// The states a `state` filter names, comma-separated as `open,waiting`; none for no filter or an
/// empty one. Refused when it names a state tickets do not have.
pub(super) fn states(filter: Option<&str>) -> Result<Option<Vec<TicketState>>, ApiError> {
    use serde::de::{IntoDeserializer, value::Error};
    match filter.map(str::trim) {
        None | Some("") => Ok(None),
        Some(list) => list
            .split(',')
            .map(str::trim)
            .map(|s| {
                TicketState::deserialize(IntoDeserializer::<Error>::into_deserializer(s))
                    .map_err(|_| ApiError::BadRequest(format!("unknown ticket state {s:?}")))
            })
            .collect::<Result<_, _>>()
            .map(Some),
    }
}

/// Tickets within the agent's customer access, most recently updated first (at most 200).
#[utoipa::path(get, path = "/api/tickets", tag = "tickets", params(TicketFilter),
    responses((status = OK, body = Vec<TicketSummary>), (status = BAD_REQUEST, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn list_tickets(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<TicketFilter>,
) -> Result<Json<Vec<TicketSummary>>, ApiError> {
    let states = states(filter.state.as_deref())?;
    let (unassigned, assignee) = match filter.assignee.as_deref().map(str::trim) {
        None | Some("") => (false, None),
        Some("none") => (true, None),
        Some("me") => (false, Some(agent.id)),
        Some(id) => (
            false,
            Some(Uuid::parse_str(id).map_err(|_| {
                ApiError::BadRequest("assignee must be me, none or an agent's id".into())
            })?),
        ),
    };
    let customer = optional_id(filter.customer.as_deref(), "customer")?;
    let requester = optional_id(filter.requester.as_deref(), "requester")?;
    let site = optional_id(filter.site.as_deref(), "site")?;
    let asset = optional_id(filter.asset.as_deref(), "asset")?;
    let topic = optional_id(filter.topic.as_deref(), "topic")?;
    let q = filter.q.as_deref().map(str::trim).filter(|q| !q.is_empty());
    let number: Option<i64> = q.and_then(|q| q.trim_start_matches('#').parse().ok());
    let pattern = q.map(crate::catalog::containing);

    // The topic and the topics under it are read once, as an array, so that the tickets that have
    // them are looked up by their index; checked ticket by ticket, as `IN (subquery)` beside the
    // other filters is, every ticket would be read.
    let mut tickets: Vec<TicketSummary> = sqlx::query_as(
        "SELECT t.id, t.number, t.title, t.state, t.priority, t.topic_id, c.name AS customer_name,
                ticket_requester_address(t.id) AS requester_email,
                coalesce(r.departed_at IS NOT NULL, false) AS requester_departed,
                a.name AS assignee_name, t.updated_at
         FROM tickets t
         JOIN customers c ON c.id = t.customer_id
         LEFT JOIN requesters r ON r.id = t.requester_id
         LEFT JOIN agents a ON a.id = t.assignee_id
         WHERE ($1::text[] IS NULL OR t.state = ANY($1))
           AND (NOT $2 OR t.assignee_id IS NULL)
           AND ($3::uuid IS NULL OR t.assignee_id = $3)
           AND ($4::uuid IS NULL OR t.customer_id = $4)
           AND ($7::uuid IS NULL OR t.requester_id = $7)
           AND ($8::uuid IS NULL
                OR EXISTS (SELECT 1 FROM ticket_sites ts WHERE ts.ticket_id = t.id AND ts.site_id = $8))
           AND ($5::text IS NULL OR t.number = $6
                OR t.title ILIKE $5 OR c.name ILIKE $5
                OR EXISTS (SELECT 1 FROM requester_addresses ra
                           WHERE ra.requester_id = t.requester_id AND ra.address ILIKE $5))
           AND ($9::uuid[] IS NULL OR t.customer_id = ANY($9))
           AND ($10::uuid IS NULL
                OR EXISTS (SELECT 1 FROM ticket_assets ta WHERE ta.ticket_id = t.id AND ta.asset_id = $10))
           AND ($11::uuid IS NULL
                OR t.topic_id = ANY (ARRAY (
                       WITH RECURSIVE under (id) AS (
                           SELECT $11::uuid
                           UNION ALL
                           SELECT tp.id FROM topics tp JOIN under u ON tp.parent_id = u.id
                       )
                       SELECT id FROM under)))
         ORDER BY t.updated_at DESC
         LIMIT 200",
    )
    .bind(states)
    .bind(unassigned)
    .bind(assignee)
    .bind(customer)
    .bind(pattern)
    .bind(number)
    .bind(requester)
    .bind(site)
    .bind(agent.customer_access.narrowing())
    .bind(asset)
    .bind(topic)
    .fetch_all(&state.db)
    .await?;
    let ids: Vec<Uuid> = tickets.iter().map(|t| t.id).collect();
    let mut sites = tickets::sites(&state.db, &ids).await?;
    let topics = topics::by_id(&state.db).await?;
    for ticket in &mut tickets {
        ticket.sites = sites.remove(&ticket.id).unwrap_or_default();
        ticket.topic = ticket.topic_id.and_then(|id| topics.get(&id).cloned());
    }
    Ok(Json(tickets))
}

/// A ticket with its messages and notes. Its parent, children and announcements leave out the
/// customers outside the agent's customer access: a parent of such a customer is given by its
/// number and title only. On a parent, a limited agent gets only the messages received from
/// requesters of their customers, and no internal note.
#[utoipa::path(get, path = "/api/tickets/{number}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = TicketDetail), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<TicketDetail>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    Ok(Json(
        tickets::detail_within(&state.db, number, &agent.customer_access, state.clock.now())
            .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewNote {
    body: String,
}

/// Adds an internal note, seen only by agents. On a parent ticket, which has children or sent
/// announcements, it needs access to all customers: notes there are about every customer the
/// failure affects, and a limited agent does not see them.
#[utoipa::path(post, path = "/api/tickets/{number}/notes", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = NewNote,
    responses((status = CREATED), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn add_note(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(note): Json<NewNote>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    if crate::parents::is_parent(&state.db, number).await? {
        agent
            .customer_access
            .require_all("write internal notes on a parent ticket")?;
    }
    agent.grant.require(Permission::WorkTickets)?;
    tickets::add_note(&state.db, number, agent.id, &note.body).await?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize, ToSchema)]
pub struct NewReply {
    body: String,
    /// The state the ticket moves to; waiting (for the requester) when omitted.
    #[serde(default)]
    then: Option<TicketState>,
    /// One of the requester's addresses, picked by the agent on a ticket the requester has not
    /// written on; needed then when they have several. Where they last wrote from on the ticket,
    /// the reply goes there, and any other address is refused. On a ticket without a requester
    /// none is picked.
    #[serde(default)]
    to: Option<String>,
}

/// Queues a reply to the ticket's requester or, on a ticket without one, to each key requester of
/// its customer at their contact address, in a message of their own; a ticket with neither cannot
/// be replied to. It is sent by e-mail shortly after.
#[utoipa::path(post, path = "/api/tickets/{number}/replies", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = NewReply,
    responses((status = ACCEPTED), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn reply(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(reply): Json<NewReply>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::Reply)?;
    let Some(sender) = &state.sender else {
        return Err(ApiError::Conflict(
            "sending mail is not configured on this help desk".into(),
        ));
    };
    tickets::reply(
        &state.db,
        sender,
        number,
        agent.id,
        &reply.body,
        reply.to.as_deref(),
        reply.then.unwrap_or(TicketState::Waiting),
    )
    .await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize, ToSchema)]
pub struct StateChange {
    state: TicketState,
}

/// Moves the ticket to another state. A closed ticket never changes.
#[utoipa::path(put, path = "/api/tickets/{number}/state", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = StateChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_state(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<StateChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    tickets::set_state(&state.db, number, change.state, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct AssigneeChange {
    /// The agent responsible from now on; null leaves the ticket unassigned.
    agent_id: Option<Uuid>,
}

/// Sets or clears the ticket's assignee.
#[utoipa::path(put, path = "/api/tickets/{number}/assignee", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = AssigneeChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_assignee(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<AssigneeChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // Taking a ticket for oneself, or giving back one's own, is working on it; anything else is
    // assigning to others.
    let current: Option<Option<Uuid>> =
        sqlx::query_scalar("SELECT assignee_id FROM tickets WHERE number = $1")
            .bind(number)
            .fetch_optional(&state.db)
            .await?;
    let current = current.ok_or(ApiError::NotFound("ticket"))?;
    let own = match change.agent_id {
        Some(target) => target == agent.id,
        None => current.is_none_or(|assignee| assignee == agent.id),
    };
    agent.grant.require(if own {
        Permission::WorkTickets
    } else {
        Permission::AssignTickets
    })?;
    tickets::assign(&state.db, number, change.agent_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The agents the ticket can be assigned to, for its choice of assignee: those who are not
/// deactivated and have access to its customer, by name.
#[utoipa::path(get, path = "/api/tickets/{number}/assignable-agents", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Vec<AgentEntry>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn assignable_agents(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Vec<AgentEntry>>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tickets WHERE number = $1)")
            .bind(number)
            .fetch_one(&state.db)
            .await?;
    if !exists {
        return Err(ApiError::NotFound("ticket"));
    }
    Ok(Json(
        sqlx::query_as(concat!(
            "SELECT a.id, a.name, a.email FROM agents a, tickets t
             WHERE t.number = $1 AND a.deactivated_at IS NULL AND ",
            crate::customer_access::agent_has_ticket_customer!(),
            " ORDER BY a.name"
        ))
        .bind(number)
        .fetch_all(&state.db)
        .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct CustomerChange {
    customer_id: Uuid,
    /// When the ticket has a requester: move the requester (and all of their tickets) too, or
    /// remove the requester from this ticket.
    requester: RequesterMove,
}

/// Moves the ticket to another customer, for when it was assigned to the wrong one.
#[utoipa::path(put, path = "/api/tickets/{number}/customer", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = CustomerChange,
    responses((status = OK, body = Moved), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn move_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<CustomerChange>,
) -> Result<Json<Moved>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // The customer moved to, like the ticket's, does not exist for the agent outside their access;
    // the move checks the ticket's again in its transaction, in case it moved since.
    agent
        .customer_access
        .require_customer(change.customer_id, "customer")?;
    agent.grant.require(Permission::MoveTickets)?;
    Ok(Json(
        tickets::move_to_customer(
            &state.db,
            number,
            change.customer_id,
            change.requester,
            &agent.customer_access,
        )
        .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct ParentChange {
    /// The number of the help desk's ticket that tracks the failure.
    parent_number: i64,
}

/// Makes the ticket a child of a parent ticket of the help desk's own organization.
#[utoipa::path(put, path = "/api/tickets/{number}/parent", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = ParentChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_parent(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<ParentChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    // After the permission, which does not depend on the parent, so that the order tells nothing.
    tickets::require_within(&state.db, change.parent_number, &agent.customer_access).await?;
    crate::parents::attach(&state.db, number, change.parent_number).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Detaches the ticket from its parent.
#[utoipa::path(delete, path = "/api/tickets/{number}/parent", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn clear_parent(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    // Detaching writes on the parent too, which a limited agent may see the number of but not
    // reach: a parent outside the access is not found, as when attaching.
    if !agent.customer_access.is_all()
        && let Some(customer) = crate::parents::customer_of_parent(&state.db, number).await?
    {
        agent.customer_access.require_customer(customer, "ticket")?;
    }
    crate::parents::detach(&state.db, number).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct ResolveChildren {
    /// Sent to each child's requester and to the key requesters of each child's customer, each
    /// person once.
    body: String,
}

/// Resolves every open or waiting child of this parent ticket, writing to each child's requester
/// and to the key requesters of each child's customer, one message to each person. Needs access to
/// all customers.
#[utoipa::path(post, path = "/api/tickets/{number}/resolve-children", tag = "tickets",
    params(("number" = i64, Path, description = "The parent ticket's number")),
    request_body = ResolveChildren,
    responses((status = OK, body = crate::parents::ResolvedChildren),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn resolve_children(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(request): Json<ResolveChildren>,
) -> Result<Json<crate::parents::ResolvedChildren>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // It writes to the key requesters of every child's customer.
    agent
        .customer_access
        .require_all("resolve the children of a parent ticket")?;
    agent.grant.require(Permission::WorkTickets)?;
    agent.grant.require(Permission::Reply)?;
    let Some(sender) = &state.sender else {
        return Err(ApiError::Conflict(
            "sending mail is not configured on this help desk".into(),
        ));
    };
    Ok(Json(
        crate::parents::resolve_children(&state.db, sender, number, agent.id, &request.body)
            .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewAnnouncement {
    /// Sent to each key requester of the customers the failure affects, each person once.
    body: String,
}

/// Sends an announcement from this parent ticket, which is not closed, to the key requesters of
/// its children's customers and of the customers that use the services it links, one message to
/// each person. No ticket changes state. Needs access to all customers.
#[utoipa::path(post, path = "/api/tickets/{number}/announcements", tag = "tickets",
    params(("number" = i64, Path, description = "The parent ticket's number")),
    request_body = NewAnnouncement,
    responses((status = CREATED, body = crate::announcements::Announcement),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn announce(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(request): Json<NewAnnouncement>,
) -> Result<(StatusCode, Json<crate::announcements::Announcement>), ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    // It writes to the key requesters of every customer the failure affects.
    agent
        .customer_access
        .require_all("send announcements from a parent ticket")?;
    agent.grant.require(Permission::Reply)?;
    let Some(sender) = &state.sender else {
        return Err(ApiError::Conflict(
            "sending mail is not configured on this help desk".into(),
        ));
    };
    let sent =
        crate::announcements::send(&state.db, sender, number, agent.id, &request.body).await?;
    Ok((StatusCode::CREATED, Json(sent)))
}

/// The most assets a ticket opened by hand links as it is opened: far more than one ticket is
/// about, and few enough that checking each stays quick.
const MAX_ASSETS_ON_OPENING: usize = 100;

#[derive(Serialize, ToSchema)]
pub struct OpenedTicket {
    number: i64,
}

/// Opens a ticket by hand for a customer within the agent's customer access, with the assets it is
/// about linked; an asset outside that access is not found. A new requester's address must be at
/// one of the customer's mail domains, unless the agent has access to all customers.
#[utoipa::path(post, path = "/api/tickets", tag = "tickets", request_body = tickets::NewTicket,
    responses((status = CREATED, body = OpenedTicket), (status = BAD_REQUEST, body = Problem),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn open_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(new): Json<tickets::NewTicket>,
) -> Result<(StatusCode, Json<OpenedTicket>), ApiError> {
    agent
        .customer_access
        .require_customer(new.customer_id, "customer")?;
    agent.grant.require(Permission::OpenTickets)?;
    // Each asset is read on its own: a bound keeps one request from asking for thousands.
    if new.asset_ids.len() > MAX_ASSETS_ON_OPENING {
        return Err(ApiError::BadRequest(format!(
            "a ticket links at most {MAX_ASSETS_ON_OPENING} assets as it is opened: open it with \
             fewer, and link the others from the ticket"
        )));
    }
    // After the permission, which does not depend on the assets, so that the order tells nothing:
    // an asset outside the access is not found, as one that does not exist, rather than refused
    // by its name as another customer's.
    for &asset in &new.asset_ids {
        catalog::require_asset_within(&state.db, asset, &agent.customer_access).await?;
    }
    let number = tickets::open(&state.db, &new, agent.id, &agent.customer_access).await?;
    Ok((StatusCode::CREATED, Json(OpenedTicket { number })))
}

#[derive(Deserialize, ToSchema)]
pub struct PriorityChange {
    priority: Priority,
}

/// Changes the ticket's priority.
#[utoipa::path(put, path = "/api/tickets/{number}/priority", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = PriorityChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_priority(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<PriorityChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    tickets::set_priority(&state.db, number, change.priority).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct TopicChange {
    /// A topic of the list, at any level and not retired, those requesters do not see included;
    /// null removes the ticket's topic. The topic the ticket already has is accepted even once
    /// retired.
    topic_id: Option<Uuid>,
}

/// Gives the ticket a topic, changes it or removes it, except on a closed ticket. A topic given
/// closes the open topic proposal on the ticket; removing the topic closes none and brings none
/// back.
#[utoipa::path(put, path = "/api/tickets/{number}/topic", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = TopicChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn set_topic(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<TopicChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    tickets::set_topic(&state.db, number, change.topic_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Accepts a proposal: it is applied as if the agent did it. A draft reply comes back to be put
/// in the composer; nothing is sent. A proposal whose content is null cannot be accepted. A
/// proposal not shown to the agent is not found. One that opens a ticket for an inbox message
/// registers a sender nobody knows with the customer, whose address must be at one of the
/// customer's mail domains, unless the agent has access to all customers.
#[utoipa::path(post, path = "/api/proposals/{id}/accept", tag = "proposals",
    params(("id" = Uuid, Path, description = "The proposal")),
    responses((status = OK, body = crate::proposals::Accepted), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn accept_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<crate::proposals::Accepted>, ApiError> {
    crate::proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent
        .grant
        .require(crate::proposals::needs(&state.db, id, true).await?)?;
    Ok(Json(
        crate::proposals::accept(&state.db, id, agent.id, &agent.customer_access).await?,
    ))
}

/// Discards a proposal. A proposal not shown to the agent is not found.
#[utoipa::path(post, path = "/api/proposals/{id}/discard", tag = "proposals",
    params(("id" = Uuid, Path, description = "The proposal")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn discard_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    crate::proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent
        .grant
        .require(crate::proposals::needs(&state.db, id, false).await?)?;
    crate::proposals::discard(&state.db, id, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The signed-in agent's unsent draft on the ticket, or null.
#[utoipa::path(get, path = "/api/tickets/{number}/draft", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Option<crate::drafts::Draft>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_draft(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Option<crate::drafts::Draft>>, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    Ok(Json(crate::drafts::get(&state.db, number, agent.id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct DraftChange {
    mode: crate::drafts::DraftMode,
    /// The text so far; empty removes the draft.
    body: String,
}

/// Saves the signed-in agent's draft on the ticket. Sending a reply or a note clears it.
#[utoipa::path(put, path = "/api/tickets/{number}/draft", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    request_body = DraftChange,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn save_draft(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
    Json(change): Json<DraftChange>,
) -> Result<StatusCode, ApiError> {
    tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(match change.mode {
        crate::drafts::DraftMode::Reply => Permission::Reply,
        crate::drafts::DraftMode::Note => Permission::WorkTickets,
    })?;
    crate::drafts::save(&state.db, number, agent.id, change.mode, &change.body).await?;
    Ok(StatusCode::NO_CONTENT)
}
