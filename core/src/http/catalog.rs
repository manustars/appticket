//! Assets, services, and the links between them and tickets.

use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use super::{ApiError, AppState, Problem, optional_id};
use crate::asset_kinds::{self, AssetKind, AssetKindIcon};
use crate::asset_link_proposals::{self, AssetLinkProposal};
use crate::asset_states::{self, AssetWithState, ProblemCount};
use crate::auth::SignedIn;
use crate::catalog::{self, Asset, AssetFields, AssetFilter, Service, ServiceDetail};
use crate::live_details::{self, AssetLiveDetails};
use crate::roles::Permission;

pub fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list_asset_kinds, create_asset_kind))
        .routes(routes!(update_asset_kind))
        .routes(routes!(list_assets))
        .routes(routes!(asset_problem_count))
        .routes(routes!(customer_assets, create_asset))
        .routes(routes!(customer_asset_live_details))
        .routes(routes!(asset_live_details))
        .routes(routes!(ticket_asset_live_details))
        .routes(routes!(customer_asset_link_proposals))
        .routes(routes!(accept_asset_link_proposal))
        .routes(routes!(discard_asset_link_proposal))
        .routes(routes!(customer_services))
        .routes(routes!(get_asset, update_asset))
        .routes(routes!(retire_asset))
        .routes(routes!(link_asset_into))
        .routes(routes!(list_services, create_service))
        .routes(routes!(get_service, update_service))
        .routes(routes!(retire_service))
        .routes(routes!(use_service, stop_using_service))
        .routes(routes!(runs_on, stops_running_on))
        .routes(routes!(link_ticket_asset, unlink_ticket_asset))
        .routes(routes!(link_ticket_service, unlink_ticket_service))
}

#[derive(Serialize, ToSchema)]
pub struct Created {
    id: Uuid,
}

/// Every asset kind the help desk manages, by name.
#[utoipa::path(get, path = "/api/asset-kinds", tag = "catalog",
    responses((status = OK, body = Vec<AssetKind>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_asset_kinds(
    State(state): State<AppState>,
    _agent: SignedIn,
) -> Result<Json<Vec<AssetKind>>, ApiError> {
    Ok(Json(asset_kinds::list(&state.db).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct AssetKindFields {
    name: String,
    /// Whether its assets move with their holder; otherwise they stay at their site.
    moves_with_holder: bool,
    /// The icon the UI draws for its assets: generic when a kind is added without one; a kind
    /// changed without one keeps its own.
    // A string parsed by the handler rather than the enum, so that an unknown icon is refused
    // with a Problem body naming the icons there are, not with axum's plain-text rejection, and
    // only once the permission is checked; the specification still names the icons.
    #[serde(default)]
    #[schema(value_type = Option<AssetKindIcon>)]
    icon: Option<String>,
}

impl AssetKindFields {
    /// The icon chosen, if any; anything but one of the icons' ids, exactly, is refused.
    fn icon(&self) -> Result<Option<AssetKindIcon>, ApiError> {
        let Some(icon) = self.icon.as_deref() else {
            return Ok(None);
        };
        AssetKindIcon::parse(icon).map(Some).ok_or_else(|| {
            let icons: Vec<&str> = AssetKindIcon::ALL.iter().map(|i| i.id()).collect();
            ApiError::BadRequest(format!(
                "there is no icon called {icon:?}: an asset kind's icon is one of {}",
                icons.join(", ")
            ))
        })
    }
}

/// Adds an asset kind; no two kinds have names that differ only in case. Its icon is generic
/// unless one is chosen.
#[utoipa::path(post, path = "/api/asset-kinds", tag = "catalog", request_body = AssetKindFields,
    responses((status = CREATED, body = Created), (status = BAD_REQUEST, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn create_asset_kind(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(fields): Json<AssetKindFields>,
) -> Result<(StatusCode, Json<Created>), ApiError> {
    agent.customer_access.require_all("manage asset kinds")?;
    agent.grant.require(Permission::ManageCatalog)?;
    let icon = fields.icon()?.unwrap_or(AssetKindIcon::Generic);
    let id = asset_kinds::create(&state.db, &fields.name, fields.moves_with_holder, icon).await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

/// Renames an asset kind, changes whether its assets move with their holder, or gives it another
/// icon; a kind changed without an icon keeps its own.
#[utoipa::path(put, path = "/api/asset-kinds/{id}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset kind")), request_body = AssetKindFields,
    responses((status = NO_CONTENT), (status = BAD_REQUEST, body = Problem),
        (status = NOT_FOUND, body = Problem), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn update_asset_kind(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(fields): Json<AssetKindFields>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("manage asset kinds")?;
    agent.grant.require(Permission::ManageCatalog)?;
    let icon = fields.icon()?;
    asset_kinds::update(&state.db, id, &fields.name, fields.moves_with_holder, icon).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Which assets to list. Every filter is optional; together they all apply.
#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AssetListFilter {
    /// Text found, ignoring case, in the name, the serial number or the holder's name, or a
    /// hardware UUID, whole or from 8 of its digits on, with or without its hyphens and braces.
    q: Option<String>,
    /// A customer's id.
    customer: Option<String>,
    /// A site's id: the assets at that site, which for a kind that moves with its holder is the
    /// holder's site while it has one.
    site: Option<String>,
    /// An asset kind's id.
    kind: Option<String>,
    /// An add-on's name: the assets it is the source of or is linked to.
    addon: Option<String>,
    /// A ticket's number: the assets it links, which the ticket shows beside its conversation.
    // A string parsed by the handler, as include_retired below, so that a bad number is refused
    // with a Problem body.
    #[param(value_type = Option<i64>)]
    ticket: Option<String>,
    /// `true` to list retired assets too, which are left out otherwise.
    // A string parsed by the handler rather than a bool, so that a bad value is refused with a
    // Problem body as the other filters are, not with axum's plain-text rejection; the
    // specification still calls it a boolean.
    #[param(value_type = Option<bool>)]
    include_retired: Option<String>,
}

/// The assets of every customer within the agent's customer access, by name; the whole list the
/// filters pick, each with its asset state and what each of its add-ons says of it now, from the
/// add-ons' bulk reads (ADR 0015). Those are kept 30 seconds in memory; an add-on not read within
/// them is waited for at most 5 seconds.
#[utoipa::path(get, path = "/api/assets", tag = "catalog", params(AssetListFilter),
    responses((status = OK, body = Vec<AssetWithState>), (status = BAD_REQUEST, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn list_assets(
    State(state): State<AppState>,
    agent: SignedIn,
    Query(filter): Query<AssetListFilter>,
) -> Result<Json<Vec<AssetWithState>>, ApiError> {
    let include_retired = match filter.include_retired.as_deref().map(str::trim) {
        None | Some("" | "false") => false,
        Some("true") => true,
        Some(_) => {
            return Err(ApiError::BadRequest(
                "the filter include_retired must be true or false".into(),
            ));
        }
    };
    let ticket = match filter.ticket.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(number) => Some(
            number
                .parse()
                .map_err(|_| ApiError::BadRequest("ticket must be a ticket's number".into()))?,
        ),
    };
    let filter = AssetFilter {
        customer: optional_id(filter.customer.as_deref(), "customer")?,
        site: optional_id(filter.site.as_deref(), "site")?,
        kind: optional_id(filter.kind.as_deref(), "kind")?,
        addon: filter
            .addon
            .map(|addon| addon.trim().to_owned())
            .filter(|addon| !addon.is_empty()),
        ticket,
        search: filter.q,
        include_retired,
    };
    let assets = catalog::assets_within(&state.db, &agent.customer_access, &filter).await?;
    Ok(Json(
        asset_states::with_states(
            &state.db,
            &state.addon_client,
            &state.clock,
            &state.asset_states,
            assets,
        )
        .await?,
    ))
}

/// The number of active assets within the agent's customer access whose asset state is a
/// problem, from the same bulk reads as the list of assets.
#[utoipa::path(get, path = "/api/assets/problem-count", tag = "catalog",
    responses((status = OK, body = ProblemCount), (status = UNAUTHORIZED, body = Problem)))]
async fn asset_problem_count(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<ProblemCount>, ApiError> {
    let problems = asset_states::problems_within(
        &state.db,
        &state.addon_client,
        &state.clock,
        &state.asset_states,
        &agent.customer_access,
    )
    .await?;
    Ok(Json(ProblemCount { problems }))
}

/// One asset, retired or not, with what the list of assets says of it, its asset state included,
/// from the same bulk reads. An asset of a customer outside the agent's customer access is not
/// found, as one that does not exist.
#[utoipa::path(get, path = "/api/assets/{id}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset")),
    responses((status = OK, body = AssetWithState), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<AssetWithState>, ApiError> {
    // Before anything is read: the add-ons are not asked about another customer's assets.
    catalog::require_asset_within(&state.db, id, &agent.customer_access).await?;
    let asset = catalog::asset(&state.db, id).await?;
    let mut with_state = asset_states::with_states(
        &state.db,
        &state.addon_client,
        &state.clock,
        &state.asset_states,
        vec![asset],
    )
    .await?;
    Ok(Json(with_state.pop().ok_or(ApiError::NotFound("asset"))?))
}

/// The customer's assets, active ones first.
#[utoipa::path(get, path = "/api/customers/{id}/assets", tag = "catalog",
    params(("id" = Uuid, Path, description = "The customer")),
    responses((status = OK, body = Vec<Asset>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn customer_assets(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Asset>>, ApiError> {
    agent.customer_access.require_customer(id, "customer")?;
    Ok(Json(catalog::assets_of(&state.db, id).await?))
}

/// Adds an asset the customer owns, with its serial number, site and holder if given.
#[utoipa::path(post, path = "/api/customers/{id}/assets", tag = "catalog",
    params(("id" = Uuid, Path, description = "The customer")), request_body = AssetFields,
    responses((status = CREATED, body = Created), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn create_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(fields): Json<AssetFields>,
) -> Result<(StatusCode, Json<Created>), ApiError> {
    agent.customer_access.require_customer(id, "customer")?;
    agent.grant.require(Permission::ManageCatalog)?;
    let id = catalog::create_asset(&state.db, id, &fields).await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

/// The live details of the customer's active assets, from the source of each and each add-on
/// linked to it, asked when this is read. The add-ons are asked all at once, a few assets at a time each, within one
/// 2-second deadline; an add-on that does not answer by then, answers anything but its live
/// details or is switched off has `details` null.
#[utoipa::path(get, path = "/api/customers/{id}/assets/live-details", tag = "catalog",
    params(("id" = Uuid, Path, description = "The customer")),
    responses((status = OK, body = Vec<AssetLiveDetails>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn customer_asset_live_details(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<AssetLiveDetails>>, ApiError> {
    // Before anything is read: the add-ons are not asked about another customer's assets.
    agent.customer_access.require_customer(id, "customer")?;
    Ok(Json(
        live_details::of_customer(&state.db, &state.addon_client, id, &state.clock).await?,
    ))
}

/// The live details of one asset, for its page: from its source, then each add-on linked to it, by
/// name, asked when this is read, as for a customer's assets. A retired asset, and one of an
/// offboarded customer, is asked about of no add-on and has none: the list is empty. An asset of a
/// customer outside the agent's customer access is not found, as one that does not exist, and no
/// add-on is asked about it.
#[utoipa::path(get, path = "/api/assets/{id}/live-details", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset")),
    responses((status = OK, body = Vec<AssetLiveDetails>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn asset_live_details(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<AssetLiveDetails>>, ApiError> {
    // Before anything is read: the add-ons are not asked about another customer's assets.
    catalog::require_asset_within(&state.db, id, &agent.customer_access).await?;
    Ok(Json(
        live_details::of_asset(&state.db, &state.addon_client, id, &state.clock).await?,
    ))
}

/// The live details of the active assets the ticket links, as for a customer's assets.
#[utoipa::path(get, path = "/api/tickets/{number}/assets/live-details", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number")),
    responses((status = OK, body = Vec<AssetLiveDetails>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn ticket_asset_live_details(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(number): Path<i64>,
) -> Result<Json<Vec<AssetLiveDetails>>, ApiError> {
    // Before anything is read: the add-ons are not asked about another customer's assets.
    crate::tickets::require_within(&state.db, number, &agent.customer_access).await?;
    Ok(Json(
        live_details::of_ticket(
            &state.db,
            &state.addon_client,
            &state.asset_states,
            number,
            &state.clock,
        )
        .await?,
    ))
}

/// The open link proposals on the customer's assets, oldest first: an add-on would supply an asset
/// that has the same hardware UUID, serial number or name as one of them, or as one that agents
/// linked into it by hand since.
#[utoipa::path(get, path = "/api/customers/{id}/asset-link-proposals", tag = "catalog",
    params(("id" = Uuid, Path, description = "The customer")),
    responses((status = OK, body = Vec<AssetLinkProposal>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn customer_asset_link_proposals(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<AssetLinkProposal>>, ApiError> {
    agent.customer_access.require_customer(id, "customer")?;
    Ok(Json(asset_link_proposals::open_of(&state.db, id).await?))
}

/// Accepts an open link proposal: the add-on is linked to the asset it is about, with its
/// reference, which from then on reaches that asset without changing anything of it. Refused when
/// the asset was retired meanwhile, when the add-on is linked to it already by another reference,
/// or when the hardware UUID the add-on sent last and the asset's both exist and differ by now:
/// they are two machines, and the proposal can only be discarded. Needs managing the catalog; an
/// offboarded customer's proposals are not accepted.
#[utoipa::path(post, path = "/api/asset-link-proposals/{id}/accept", tag = "catalog",
    params(("id" = Uuid, Path, description = "The link proposal")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn accept_asset_link_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    asset_link_proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    asset_link_proposals::accept(&state.db, id, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Discards an open link proposal: the add-on's next attempt with its reference creates its own
/// asset. Needs managing the catalog; an offboarded customer's proposals are not discarded.
#[utoipa::path(post, path = "/api/asset-link-proposals/{id}/discard", tag = "catalog",
    params(("id" = Uuid, Path, description = "The link proposal")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn discard_asset_link_proposal(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    asset_link_proposals::require_within(&state.db, id, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    asset_link_proposals::discard(&state.db, id, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The services the customer uses, each with the count of the customers within the agent's
/// customer access that use it.
#[utoipa::path(get, path = "/api/customers/{id}/services", tag = "catalog",
    params(("id" = Uuid, Path, description = "The customer")),
    responses((status = OK, body = Vec<Service>), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn customer_services(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<Vec<Service>>, ApiError> {
    agent.customer_access.require_customer(id, "customer")?;
    Ok(Json(
        catalog::services_of(&state.db, id, &agent.customer_access).await?,
    ))
}

/// Changes an asset's kind, name, serial number, site and holder; those left out are cleared. The
/// site and the holder belong to the asset's customer; the site is not retired, the holder has not
/// departed, and a retired asset has no holder.
#[utoipa::path(put, path = "/api/assets/{id}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset")), request_body = AssetFields,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn update_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(fields): Json<AssetFields>,
) -> Result<StatusCode, ApiError> {
    catalog::require_asset_within(&state.db, id, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::update_asset(&state.db, id, &fields).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Retires an asset: it stays on its tickets but gets no new links.
#[utoipa::path(post, path = "/api/assets/{id}/retire", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn retire_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    catalog::require_asset_within(&state.db, id, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::retire_asset(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The asset an asset an add-on supplied is linked into.
#[derive(Deserialize, ToSchema)]
pub struct LinkInto {
    /// Another active asset of the same customer, which the asset is.
    asset_id: Uuid,
}

/// Links an asset an add-on supplied into another active asset of its customer that it is, for the
/// pair no link proposal matched: the add-on that is its source is linked to the chosen asset with
/// its reference, as when a link proposal is accepted, and the asset is retired, with no reference
/// any more. Its tickets that are not closed link the chosen asset in its place; closed ones keep
/// it. The services that run on it run on the chosen asset in its place, whichever customers use
/// them. The other add-ons linked to it become linked to the chosen asset with their references, its
/// open link proposals are about the chosen asset from then on, those that could not be accepted
/// there being discarded, and the chosen asset takes its holder unless it has one. Refused for an
/// asset entered by hand, a retired asset on either side, two assets of different customers or of
/// the same add-on, a chosen asset that add-on is linked to already or that another add-on linked
/// to the asset is the source of or linked to, and two assets whose hardware UUIDs both exist and
/// differ. Needs managing the catalog; either asset of a customer outside the agent's customer
/// access is not found, as one that does not exist. Not undone by hand: each add-on unlinks itself
/// when the asset leaves its system.
#[utoipa::path(post, path = "/api/assets/{id}/link-into", tag = "catalog",
    params(("id" = Uuid, Path, description = "The asset an add-on supplied")), request_body = LinkInto,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = FORBIDDEN, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn link_asset_into(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(link): Json<LinkInto>,
) -> Result<StatusCode, ApiError> {
    catalog::require_asset_within(&state.db, id, &agent.customer_access).await?;
    catalog::require_asset_within(&state.db, link.asset_id, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    crate::linked_addons::link_into(&state.db, id, link.asset_id, agent.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Every service the help desk provides, active ones first, whatever the agent's customer access;
/// the count of the customers that use each is made of those within it.
#[utoipa::path(get, path = "/api/services", tag = "catalog",
    responses((status = OK, body = Vec<Service>), (status = UNAUTHORIZED, body = Problem)))]
async fn list_services(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Vec<Service>>, ApiError> {
    Ok(Json(
        catalog::services(&state.db, &agent.customer_access).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct NewService {
    name: String,
    #[serde(default)]
    description: String,
}

/// Adds a service; the help desk's own organization uses it from the start. Adding, changing and
/// retiring a service, which all customers share, needs access to all customers.
#[utoipa::path(post, path = "/api/services", tag = "catalog", request_body = NewService,
    responses((status = CREATED, body = Created), (status = CONFLICT, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn create_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Json(new): Json<NewService>,
) -> Result<(StatusCode, Json<Created>), ApiError> {
    agent.customer_access.require_all("add services")?;
    agent.grant.require(Permission::ManageCatalog)?;
    let id = catalog::create_service(&state.db, &new.name, &new.description).await?;
    Ok((StatusCode::CREATED, Json(Created { id })))
}

/// A service with the customers that use it and the assets it runs on, those within the agent's
/// customer access.
#[utoipa::path(get, path = "/api/services/{id}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service")),
    responses((status = OK, body = ServiceDetail), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn get_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<Json<ServiceDetail>, ApiError> {
    Ok(Json(
        catalog::service_detail(&state.db, id, &agent.customer_access).await?,
    ))
}

/// The customer starts using the service. A customer outside the agent's customer access is not
/// found.
#[utoipa::path(put, path = "/api/services/{id}/customers/{customer}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service"),
        ("customer" = Uuid, Path, description = "The customer")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn use_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((id, customer)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    agent
        .customer_access
        .require_customer(customer, "customer")?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::use_service(&state.db, id, customer).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The customer stops using the service (refused while its tickets refer to it). A customer
/// outside the agent's customer access is not found.
#[utoipa::path(delete, path = "/api/services/{id}/customers/{customer}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service"),
        ("customer" = Uuid, Path, description = "The customer")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn stop_using_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((id, customer)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    agent
        .customer_access
        .require_customer(customer, "customer")?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::stop_using_service(&state.db, id, customer).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Records that the service runs on the asset. An asset outside the agent's customer access is not
/// found.
#[utoipa::path(put, path = "/api/services/{id}/assets/{asset}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service"),
        ("asset" = Uuid, Path, description = "The asset")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn runs_on(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((id, asset)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    catalog::require_asset_within(&state.db, asset, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::runs_on(&state.db, id, asset, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Records that the service no longer runs on the asset. An asset outside the agent's customer
/// access is not found.
#[utoipa::path(delete, path = "/api/services/{id}/assets/{asset}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service"),
        ("asset" = Uuid, Path, description = "The asset")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = UNAUTHORIZED, body = Problem)))]
async fn stops_running_on(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((id, asset)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    catalog::require_asset_within(&state.db, asset, &agent.customer_access).await?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::runs_on(&state.db, id, asset, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Links an asset of the ticket's customer to the ticket.
#[utoipa::path(put, path = "/api/tickets/{number}/assets/{asset}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number"),
        ("asset" = Uuid, Path, description = "The asset")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn link_ticket_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((number, asset)): Path<(i64, Uuid)>,
) -> Result<StatusCode, ApiError> {
    crate::tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    // After the permission, which does not depend on the asset, so that the order tells nothing:
    // an asset outside the access is not found, as one that does not exist, rather than refused
    // by its name as another customer's.
    catalog::require_asset_within(&state.db, asset, &agent.customer_access).await?;
    catalog::link_asset(&state.db, number, asset, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Unlinks an asset from the ticket.
#[utoipa::path(delete, path = "/api/tickets/{number}/assets/{asset}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number"),
        ("asset" = Uuid, Path, description = "The asset")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn unlink_ticket_asset(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((number, asset)): Path<(i64, Uuid)>,
) -> Result<StatusCode, ApiError> {
    crate::tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    catalog::link_asset(&state.db, number, asset, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Links a service the ticket's customer uses to the ticket.
#[utoipa::path(put, path = "/api/tickets/{number}/services/{service}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number"),
        ("service" = Uuid, Path, description = "The service")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn link_ticket_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((number, service)): Path<(i64, Uuid)>,
) -> Result<StatusCode, ApiError> {
    crate::tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    catalog::link_service(&state.db, number, service, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Unlinks a service from the ticket.
#[utoipa::path(delete, path = "/api/tickets/{number}/services/{service}", tag = "tickets",
    params(("number" = i64, Path, description = "The ticket's number"),
        ("service" = Uuid, Path, description = "The service")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn unlink_ticket_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path((number, service)): Path<(i64, Uuid)>,
) -> Result<StatusCode, ApiError> {
    crate::tickets::require_within(&state.db, number, &agent.customer_access).await?;
    agent.grant.require(Permission::WorkTickets)?;
    catalog::link_service(&state.db, number, service, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Renames a service or changes its description; needs access to all customers.
#[utoipa::path(put, path = "/api/services/{id}", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service")), request_body = NewService,
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn update_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
    Json(fields): Json<NewService>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("change services")?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::update_service(&state.db, id, &fields.name, &fields.description).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Retires a service: it stays on its tickets but gets no new links or users. Needs access to all
/// customers.
#[utoipa::path(post, path = "/api/services/{id}/retire", tag = "catalog",
    params(("id" = Uuid, Path, description = "The service")),
    responses((status = NO_CONTENT), (status = NOT_FOUND, body = Problem),
        (status = CONFLICT, body = Problem), (status = UNAUTHORIZED, body = Problem)))]
async fn retire_service(
    State(state): State<AppState>,
    agent: SignedIn,
    Path(id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    agent.customer_access.require_all("retire services")?;
    agent.grant.require(Permission::ManageCatalog)?;
    catalog::retire_service(&state.db, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
