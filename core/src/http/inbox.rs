use axum::{
    Json,
    extract::{Path, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use utoipa::ToSchema;
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::{ApiError, AppState, Problem};
use crate::auth::SignedIn;
use crate::customer_access::CustomerAccess;
use crate::error::Error;
use crate::inbox_time_limit::{self, Standing, State as Stands};
use crate::roles::Permission;
use crate::slas::Amount;
use crate::tickets::FollowedTicket;
use crate::triage;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_inbox))
        .routes(routes!(count_inbox))
        .routes(routes!(inbox_message))
        .routes(routes!(open_ticket))
        .routes(routes!(attach))
        .routes(routes!(discard))
        .routes(routes!(inbox_time_limit, set_inbox_time_limit))
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct InboxMessage {
    id: Uuid,
    /// The open triage proposal of an add-on, if any, or else one this version does not know, whose
    /// content is null. An agent limited to some customers gets it only when it opens a ticket for
    /// one of them, attaches the message to a ticket of one of them, or discards the message.
    #[sqlx(skip)]
    proposal: Option<crate::proposals::ProposalView>,
    from_address: String,
    from_name: Option<String>,
    /// When the sender is a departed requester, the customer they left: their messages wait here
    /// and no ticket is opened for them there.
    departed_from: Option<String>,
    /// The closed ticket the message answers, which a ticket opened from the message follows;
    /// empty when it answers a ticket that is not closed, or none.
    #[sqlx(skip)]
    answers_closed: Option<FollowedTicket>,
    /// A mail system wrote it by itself, such as an out-of-office reply: it waits here rather than
    /// open a ticket, whoever its sender is.
    automatic: bool,
    /// Only an agent with access to all customers can open a ticket from the message, by hand or by
    /// accepting a proposal: nobody knows its sender, whose address the signed-in agent may register
    /// with none of the customers they can open tickets for. Do not offer it then. Never set for an
    /// agent with access to all customers. When it is not set, opening may still be refused for
    /// another reason, which the refusal says.
    #[sqlx(skip)]
    opening_needs_all_customers: bool,
    subject: String,
    /// The first 300 characters of the message's text; the whole text comes with the message alone.
    preview: String,
    /// Whether the text goes on after the preview.
    preview_is_cut: bool,
    #[serde(with = "time::serde::rfc3339")]
    received_at: OffsetDateTime,
    /// By when the message should be sorted, and where it stands now, by the inbox time limit;
    /// empty when none is set, and when it cannot be counted, as in the coverage of a default SLA
    /// with no hours on any day.
    #[sqlx(skip)]
    time_limit: Option<Standing>,
}

/// A message waiting in the inbox, with its whole text.
#[derive(Serialize, ToSchema)]
pub struct WholeInboxMessage {
    #[serde(flatten)]
    message: InboxMessage,
    body_text: String,
}

/// How many messages wait in the inbox, and how many of them are near the inbox time limit or past
/// it as they are counted.
#[derive(Serialize, ToSchema)]
pub struct InboxCount {
    /// As many as the inbox lists to the agent.
    waiting: usize,
    /// How many of them are near the limit; none while no limit is set, or it cannot be counted.
    near: usize,
    /// How many of them are past the limit; none while no limit is set, or it cannot be counted.
    past: usize,
}

/// The end of a query on the messages `m` that the inbox lists to an agent whose narrowing is $1,
/// 200 at most, the oldest first, and which also meet the condition given, if any. The list and its
/// count both end so. Expands to a literal, to put into `concat!`.
macro_rules! listed_in_the_inbox {
    ($($and:literal)?) => {
        concat!(
            " WHERE m.direction = 'inbound' AND m.ticket_id IS NULL AND m.discarded_at IS NULL
                AND ($1::uuid[] IS NULL OR ",
            triage::attributed_customer!(),
            " = ANY($1)) ",
            $($and,)?
            " ORDER BY m.created_at
              LIMIT 200",
        )
    };
}

/// Messages waiting in the inbox, oldest first. An agent limited to some customers gets only the
/// messages whose sender leads to one of them for certain: a departed requester, or an address or
/// domain of an offboarded customer, with nothing about the sender leading to another customer.
#[utoipa::path(get, path = "/api/inbox", tag = "inbox",
    responses((status = OK, body = Vec<InboxMessage>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_inbox(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Vec<InboxMessage>>, ApiError> {
    Ok(Json(waiting(&state, None, &agent.customer_access).await?))
}

/// How many messages the inbox lists to the agent, and how many of them are near or past the inbox
/// time limit, without the messages: every page of the UI asks for it.
#[utoipa::path(get, path = "/api/inbox/count", tag = "inbox",
    responses((status = OK, body = InboxCount), (status = UNAUTHORIZED, body = Problem)))]
async fn count_inbox(
    State(AppState { db, clock, .. }): State<AppState>,
    agent: SignedIn,
) -> Result<Json<InboxCount>, ApiError> {
    let arrived: Vec<OffsetDateTime> = sqlx::query_scalar(concat!(
        "SELECT m.created_at FROM messages m",
        listed_in_the_inbox!(),
    ))
    .bind(agent.customer_access.narrowing())
    .fetch_all(&db)
    .await?;
    let mut count = InboxCount {
        waiting: arrived.len(),
        near: 0,
        past: 0,
    };
    if let Some(limit) = inbox_time_limit::counted(&mut *db.acquire().await?).await? {
        let now = clock.now();
        for standing in arrived.iter().filter_map(|at| limit.standing(*at, now)) {
            match standing.state {
                Stands::InTime => {}
                Stands::Near => count.near += 1,
                Stands::Past => count.past += 1,
            }
        }
    }
    Ok(Json(count))
}

/// A message waiting in the inbox, with its whole text, for the agents the inbox shows it to. One
/// that left the inbox, on a ticket or discarded, is not found.
#[utoipa::path(get, path = "/api/inbox/{id}", tag = "inbox",
    params(("id" = Uuid, Path, description = "The inbox message")),
    responses((status = OK, body = WholeInboxMessage), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn inbox_message(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<WholeInboxMessage>, ApiError> {
    triage::require_within(&state.db, id, &agent.customer_access).await?;
    let message = waiting(&state, Some(id), &agent.customer_access)
        .await?
        .pop()
        .ok_or(Error::NotFound("message"))?;
    let body_text = sqlx::query_scalar("SELECT body_text FROM messages WHERE id = $1")
        .bind(id)
        .fetch_one(&state.db)
        .await?;
    Ok(Json(WholeInboxMessage { message, body_text }))
}

/// The messages waiting in the inbox that an agent with `access` is shown, oldest first, or only
/// the message `id` of them. The database cuts the previews, so that no text is read whole.
async fn waiting(
    AppState { db, clock, .. }: &AppState,
    id: Option<Uuid>,
    access: &CustomerAccess,
) -> Result<Vec<InboxMessage>, ApiError> {
    let mut messages: Vec<InboxMessage> = sqlx::query_as(concat!(
        "SELECT m.id, m.from_address, m.from_name, m.automatic, m.subject,
                left(m.body_text, 300) AS preview,
                char_length(left(m.body_text, 301)) > 300 AS preview_is_cut,
                m.created_at AS received_at, c.name AS departed_from
         FROM messages m
         LEFT JOIN requester_addresses a ON a.address = m.from_address
         LEFT JOIN requesters r ON r.id = a.requester_id AND r.departed_at IS NOT NULL
         LEFT JOIN customers c ON c.id = r.customer_id",
        listed_in_the_inbox!("AND ($2::uuid IS NULL OR m.id = $2)"),
    ))
    .bind(access.narrowing())
    .bind(id)
    .fetch_all(db)
    .await?;
    let ids: Vec<Uuid> = messages.iter().map(|m| m.id).collect();
    for (message, proposal) in crate::proposals::open_on_messages(db, &ids, access).await? {
        if let Some(m) = messages.iter_mut().find(|m| m.id == message) {
            m.proposal = Some(proposal);
        }
    }
    for closed in triage::answered_closed(db, &ids, access).await? {
        if let Some(m) = messages.iter_mut().find(|m| m.id == closed.message) {
            m.answers_closed = Some(closed.ticket);
        }
    }
    let senders = messages.iter().map(|m| m.from_address.clone()).collect();
    let needing = triage::senders_needing_all_customers(db, senders, access).await?;
    for message in &mut messages {
        message.opening_needs_all_customers = needing.contains(&message.from_address);
    }
    if let Some(limit) = inbox_time_limit::counted(&mut *db.acquire().await?).await? {
        let now = clock.now();
        for message in &mut messages {
            message.time_limit = limit.standing(message.received_at, now);
        }
    }
    Ok(messages)
}

#[derive(Deserialize, ToSchema)]
pub struct OpenTicket {
    /// The customer the new ticket belongs to.
    customer_id: Uuid,
}

#[derive(Serialize, ToSchema)]
pub struct OpenedTicket {
    number: i64,
}

/// Opens a ticket for an inbox message; its sender becomes the ticket's requester. A sender nobody
/// knows is registered with the customer, by an agent without access to all customers only at one of
/// the customer's mail domains.
#[utoipa::path(post, path = "/api/inbox/{id}/ticket", tag = "inbox",
    params(("id" = Uuid, Path, description = "The inbox message")),
    request_body = OpenTicket,
    responses((status = CREATED, body = OpenedTicket), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn open_ticket(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(request): Json<OpenTicket>,
) -> Result<(StatusCode, Json<OpenedTicket>), ApiError> {
    triage::require_within(&state.db, id, &agent.customer_access).await?;
    agent
        .customer_access
        .require_customer(request.customer_id, "customer")?;
    agent.grant.require(Permission::SortInbox)?;
    let number = triage::open_ticket(
        &state.db,
        &state.clock,
        id,
        request.customer_id,
        &agent.customer_access,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(OpenedTicket { number })))
}

#[derive(Deserialize, ToSchema)]
pub struct Attach {
    /// The number of the ticket the message belongs to.
    ticket_number: i64,
}

/// Attaches an inbox message to an existing ticket.
#[utoipa::path(post, path = "/api/inbox/{id}/attach", tag = "inbox",
    params(("id" = Uuid, Path, description = "The inbox message")),
    request_body = Attach,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn attach(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(request): Json<Attach>,
) -> Result<StatusCode, ApiError> {
    triage::require_within(&state.db, id, &agent.customer_access).await?;
    crate::tickets::require_within(&state.db, request.ticket_number, &agent.customer_access)
        .await?;
    agent.grant.require(Permission::SortInbox)?;
    triage::attach(
        &state.db,
        &state.clock,
        id,
        request.ticket_number,
        agent.id,
        &agent.customer_access,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Discards an inbox message. It stays stored but leaves the inbox.
#[utoipa::path(post, path = "/api/inbox/{id}/discard", tag = "inbox",
    params(("id" = Uuid, Path, description = "The inbox message")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn discard(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    triage::require_within(&state.db, id, &agent.customer_access).await?;
    agent.grant.require(Permission::SortInbox)?;
    triage::discard(&state.db, &state.clock, id, &agent.customer_access).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The time within which a message waiting in the inbox should be sorted.
#[derive(Serialize, Deserialize, ToSchema)]
pub struct InboxTimeLimit {
    /// In minutes or hours, at least 1 and at most 720 hours, 43,200 minutes; null for no limit.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required = true)]
    limit: Option<Amount>,
}

/// The inbox time limit as it holds now.
#[derive(Serialize, ToSchema)]
pub struct CurrentInboxTimeLimit {
    #[serde(flatten)]
    time_limit: InboxTimeLimit,
    /// Whether a limit can be counted now: not in the coverage of a default SLA with no hours on any
    /// day, nor while the core does not know the installation's country or time zone. While it
    /// cannot, the messages in the inbox carry none.
    can_be_counted: bool,
}

/// The inbox time limit, one for the installation. It counts from when a message arrived, in the
/// coverage of the default SLA, and by the clock while no SLA exists.
#[utoipa::path(get, path = "/api/inbox-time-limit", tag = "inbox",
    responses((status = OK, body = CurrentInboxTimeLimit), (status = UNAUTHORIZED, body = Problem)))]
async fn inbox_time_limit(
    State(state): State<AppState>,
    _agent: SignedIn,
) -> Result<Json<CurrentInboxTimeLimit>, ApiError> {
    let limit = inbox_time_limit::limit(&state.db).await?;
    Ok(Json(CurrentInboxTimeLimit {
        time_limit: InboxTimeLimit { limit },
        can_be_counted: inbox_time_limit::can_be_counted(&state.db, state.clock.now()).await?,
    }))
}

/// Sets the inbox time limit, or takes it away with null, for the messages waiting now too. It
/// needs the permission to manage SLAs and access to all customers. A limit in working days, one
/// longer than 720 hours and one that cannot be counted are refused with a sentence.
#[utoipa::path(put, path = "/api/inbox-time-limit", tag = "inbox", request_body = InboxTimeLimit,
    responses((status = NO_CONTENT), (status = CONFLICT, body = Problem),
        (status = FORBIDDEN, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn set_inbox_time_limit(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(InboxTimeLimit { limit }): Json<InboxTimeLimit>,
) -> Result<StatusCode, ApiError> {
    super::slas::require_managing(&agent)?;
    inbox_time_limit::set_limit(&state.db, limit, state.clock.now()).await?;
    Ok(StatusCode::NO_CONTENT)
}
