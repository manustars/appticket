//! The HTTP API the agents' UI uses. Its OpenAPI specification is served at /api/openapi.json.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use axum::{
    Json, Router,
    extract::{FromRequestParts, State},
    http::{HeaderValue, StatusCode, header, request::Parts},
    middleware::from_fn_with_state,
    response::{IntoResponse, Response},
    routing::get,
};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::{OpenApi, ToSchema};
use utoipa_axum::{router::OpenApiRouter, routes};
use uuid::Uuid;

use crate::auth::{self, Activity, SESSION_COOKIE, SessionLimits, SignedIn};
use crate::mail_status::MailStatus;
use crate::outbound::Sender;
use crate::sign_in_limits::{Guarded, SignInLimits};
use crate::slas::{Day, PriorityTime, SlaRefused};
use crate::solution::{OutgoingMail, SolutionRefused};
use crate::ticket_deadlines::Kind;
use crate::waiting::WaitingRefused;
use crate::working_time::NoAnswer;
use client_address::ClientAddress;

mod addon;
mod addon_catalog;
mod addon_conflicts;
mod addon_names;
mod admin;
mod browser_headers;
mod catalog;
mod client_address;
mod customers;
mod directory;
pub mod exports;
mod figures_per_agent;
mod identity_provider;
mod imports;
mod inbox;
mod own_pages;
mod portal;
mod portal_identity_provider;
mod remote_access;
mod slas;
mod statistics;
mod tickets;
mod topics;
mod web;
pub mod what_ifs;

pub use browser_headers::{FrameAncestors, parse_frame_ancestors};
pub use client_address::{TrustedProxies, parse_proxies};
pub use identity_provider::connect as connect_identity_provider;
pub use own_pages::OwnOrigin;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Help desk core API",
        description = "API of the help desk core.\n\nAn agent's requests carry the session \
            cookie `hd_session`. A request that also carries the header `hd-refresh`, with any \
            value, is one the UI makes on its own, such as a periodic refresh: it needs a live \
            session, on every route, but is no activity of the agent's and does not keep the \
            session open (ADR 0013).\n\nA requester's requests to the portal's API, under \
            `/api/portal`, carry the session cookie `hd_portal_session` instead, which the \
            browser sends there only; each cookie opens its own API and not the other. The \
            header `hd-refresh` means the same there.\n\nA request with either cookie that changes \
            something (any method but GET, HEAD and OPTIONS) is taken only from the \
            installation's own pages, on every route: one that the browser says another site \
            started, in `Sec-Fetch-Site` or, without it, in `Origin`, is refused (403) with the \
            `code` `not_from_own_pages` before anything is read or changed. A request with \
            neither header, or without the cookies, such as an add-on's, is not checked."
    ),
    components(schemas(
        TicketStateChangedEvent,
        crate::live_details::LiveDetails,
        crate::asset_states::AssetStatesAnswer,
        crate::remote_access::RemoteAccessLinkRequest,
        crate::remote_access::RemoteAccessLinkAnswer,
        crate::remote_access::RemoteAccessRefused
    ))
)]
struct ApiDoc;

/// The body of a `ticket.state_changed` delivery to an add-on.
#[derive(ToSchema)]
#[allow(dead_code)] // Only describes the body in the specification.
struct TicketStateChangedEvent {
    /// The same on every retry: skip an id already handled.
    id: Uuid,
    /// `ticket.state_changed`.
    kind: String,
    created_at: time::OffsetDateTime,
    data: crate::tickets::TicketStateChanged,
}

/// The specification with the events the core sends to add-ons as webhooks (sdk/README.md).
fn with_events(mut spec: utoipa::openapi::OpenApi) -> utoipa::openapi::OpenApi {
    use utoipa::openapi::{
        ContentBuilder, HttpMethod, PathItem, PathsBuilder, Ref, Required, Response,
        path::OperationBuilder, request_body::RequestBodyBuilder,
    };
    let operation = OperationBuilder::new()
        .summary(Some("A ticket's state changed"))
        .description(Some(
            "Sent as `POST <url>/events` to the add-ons registered for `ticket.state_changed`, \
             signed with the add-on's event secret and retried until the add-on answers 2xx.",
        ))
        .request_body(Some(
            RequestBodyBuilder::new()
                .content(
                    "application/json",
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("TicketStateChangedEvent")))
                        .build(),
                )
                .required(Some(Required::True))
                .build(),
        ))
        .response(
            "2XX",
            Response::new("Delivered: the core does not send it again."),
        )
        .build();
    spec.webhooks = Some(
        PathsBuilder::new()
            .path(
                crate::addons::TICKET_STATE_CHANGED,
                PathItem::new(HttpMethod::Post, operation),
            )
            .path(
                "live_details",
                PathItem::new(HttpMethod::Get, live_details()),
            )
            .path(
                "asset_states",
                PathItem::new(HttpMethod::Get, asset_states()),
            )
            .path(
                "remote_access",
                PathItem::new(HttpMethod::Post, remote_access_link()),
            )
            .build(),
    );
    spec
}

/// A path or header parameter of a request the core makes of an add-on.
fn addon_parameter(
    name: &str,
    place: utoipa::openapi::path::ParameterIn,
    description: &str,
) -> utoipa::openapi::path::Parameter {
    use utoipa::openapi::{
        Required,
        path::ParameterBuilder,
        schema::{ObjectBuilder, Type},
    };
    ParameterBuilder::new()
        .name(name)
        .parameter_in(place)
        .required(Required::True)
        .description(Some(description))
        .schema(Some(ObjectBuilder::new().schema_type(Type::String)))
        .build()
}

/// The request the core makes of an add-on for a link to one view of an asset (sdk/README.md,
/// "Remote access").
fn remote_access_link() -> utoipa::openapi::path::Operation {
    use utoipa::openapi::{
        ContentBuilder, Ref, Required, Response, path::OperationBuilder, path::ParameterIn,
        request_body::RequestBodyBuilder,
    };
    let json = |schema: &str| {
        ContentBuilder::new()
            .schema(Some(Ref::from_schema_name(schema)))
            .build()
    };
    OperationBuilder::new()
        .summary(Some("A link to one view of an asset"))
        .description(Some(format!(
            "Asked as `POST <url>/assets/{{reference}}/remote-access` of the add-on an agent opens \
             remote access through, which offers the view in its live details, once the core has \
             checked the agent's permission and customer access and recorded the remote session. \
             The core waits {} seconds at most; any answer but these two, or none in time, is the \
             add-on's failure, recorded so. The link goes to the agent's browser only: the core \
             neither keeps nor logs it.",
            crate::remote_access::LINK_TIMEOUT.as_secs(),
        )))
        .parameter(addon_parameter(
            "reference",
            ParameterIn::Path,
            "The add-on's reference for the asset, percent-encoded as one path segment.",
        ))
        .parameter(addon_parameter(
            crate::addons::HEADER_TIMESTAMP,
            ParameterIn::Header,
            "Seconds since the Unix epoch when the core asked.",
        ))
        .parameter(addon_parameter(
            crate::addons::HEADER_SIGNATURE,
            ParameterIn::Header,
            "`sha256=` and the hex HMAC-SHA-256 of `<hd-timestamp>.POST \
             /assets/<reference>/remote-access`, a line feed and the raw body, the reference not \
             percent-encoded, keyed with the add-on's event secret.",
        ))
        .request_body(Some(
            RequestBodyBuilder::new()
                .content("application/json", json("RemoteAccessLinkRequest"))
                .required(Some(Required::True))
                .build(),
        ))
        .response(
            "200",
            Response::builder()
                .description("The link, its end and the add-on's identifier for the session.")
                .content("application/json", json("RemoteAccessLinkAnswer"))
                .build(),
        )
        .response(
            "409",
            Response::builder()
                .description("The add-on gives no link, for the reason it names.")
                .content("application/json", json("RemoteAccessRefused"))
                .build(),
        )
        .build()
}

/// The read the core makes of an add-on for an asset's live details (sdk/README.md).
fn live_details() -> utoipa::openapi::path::Operation {
    use utoipa::openapi::{
        ContentBuilder, Ref, Response,
        path::{OperationBuilder, ParameterIn},
    };
    OperationBuilder::new()
        .summary(Some("The live details of an asset"))
        .description(Some(format!(
            "Asked as `GET <url>/assets/{{reference}}` of the source of an asset and of each \
             add-on linked to it, each with its own reference for the asset, whenever agents look \
             at the asset; at most {} reads \
             of one add-on at once. The core waits {} seconds at most; an add-on that does not \
             answer in time, answers another status (404 too) or something that is not live \
             details has its details shown as unavailable. A label may also be a single string, \
             taken as English. A key the core does not know is left out. Instants are RFC 3339.",
            crate::live_details::READS_PER_ADDON,
            crate::live_details::TIMEOUT.as_secs(),
        )))
        .parameter(addon_parameter(
            "reference",
            ParameterIn::Path,
            "The add-on's reference for the asset, percent-encoded as one path segment.",
        ))
        .parameter(addon_parameter(
            crate::addons::HEADER_TIMESTAMP,
            ParameterIn::Header,
            "Seconds since the Unix epoch when the core asked.",
        ))
        .parameter(addon_parameter(
            crate::addons::HEADER_SIGNATURE,
            ParameterIn::Header,
            "`sha256=` and the hex HMAC-SHA-256 of `<hd-timestamp>.GET /assets/<reference>`, \
             the reference not percent-encoded, keyed with the add-on's event secret.",
        ))
        .response(
            "200",
            Response::builder()
                .description("The asset's live details.")
                .content(
                    "application/json",
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("LiveDetails")))
                        .build(),
                )
                .build(),
        )
        .build()
}

/// The bulk read the core makes of an add-on for the states of all its assets (sdk/README.md).
fn asset_states() -> utoipa::openapi::path::Operation {
    use crate::asset_states::{KEPT, MAX_ANSWER_BYTES, MAX_ASSETS, TIMEOUT};
    use utoipa::openapi::{
        ContentBuilder, Ref, Response,
        path::{OperationBuilder, ParameterIn},
    };
    OperationBuilder::new()
        .summary(Some("The states of all the add-on's assets"))
        .description(Some(format!(
            "Optional. Asked as `GET <url>/assets` of each switched-on add-on that is the source \
             of, or is linked to, an asset in the agents' asset list, problem count or single \
             asset read, or an asset of a ticket in the agents' ticket list, for every asset it \
             supplies or is linked to. The core waits {} seconds at most and keeps the \
             answer, or the lack of one, {} seconds in memory, never in the database, shared by \
             every agent, with one read of an add-on at a time. An add-on that does not answer in \
             time has no answer for its assets; one that answers another status (404 too, as one \
             that does not offer the read) or something that is not asset states (an unknown \
             state, more than {MAX_ASSETS} assets, more than {} MiB) gives them no state. An asset \
             it leaves out has no answer from it. A summary may also be a single string, taken as \
             English.",
            TIMEOUT.as_secs(),
            KEPT.as_secs(),
            MAX_ANSWER_BYTES / (1024 * 1024),
        )))
        .parameter(addon_parameter(
            crate::addons::HEADER_TIMESTAMP,
            ParameterIn::Header,
            "Seconds since the Unix epoch when the core asked.",
        ))
        .parameter(addon_parameter(
            crate::addons::HEADER_SIGNATURE,
            ParameterIn::Header,
            "`sha256=` and the hex HMAC-SHA-256 of `<hd-timestamp>.GET /assets`, keyed with the \
             add-on's event secret.",
        ))
        .response(
            "200",
            Response::builder()
                .description("The state of each of its assets.")
                .content(
                    "application/json",
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("AssetStatesAnswer")))
                        .build(),
                )
                .build(),
        )
        .build()
}

/// What every handler can reach.
#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    /// The help desk's own address, when sending mail is configured.
    pub sender: Option<Sender>,
    /// What reading and sending mail last did.
    pub mail: MailStatus,
    /// The limits on failed sign-ins.
    pub sign_in_limits: SignInLimits,
    /// How long agents' sessions last.
    pub session_limits: SessionLimits,
    /// The reverse proxies whose forwarded client addresses are believed.
    pub trusted_proxies: TrustedProxies,
    /// Where the installation's own pages are, which changes with a session are taken from.
    pub own_origin: OwnOrigin,
    /// The OpenID Connect identity provider agents may sign in through, when configured.
    pub identity_provider: Option<Arc<crate::oidc::Provider>>,
    /// What signing in through the identity provider last did, when one is configured.
    pub identity_provider_activity: Option<crate::mail_status::Tracker>,
    /// The identity provider for requesters, which they may sign in to the portal through, when
    /// configured.
    pub portal_identity_provider: Option<Arc<crate::oidc::Provider>>,
    /// The client the core calls add-ons with ([`crate::addons::http_client`]).
    pub addon_client: reqwest::Client,
    /// The time tickets are opened, written on and changed at, remote sessions are recorded and read
    /// by, the add-ons' bulk reads of asset states kept, and the values of live details told current
    /// or old.
    pub clock: crate::clock::Clock,
    /// The add-ons' bulk reads of asset states, kept in memory and shared by every agent.
    pub asset_states: crate::asset_states::Cache,
    /// Where requesters' sign-in links lead and who sends them, when the deployment says both.
    pub portal_links: Option<crate::portal::LinkSender>,
    /// Work a request leaves running once it has answered, such as sending a sign-in link, so
    /// that how long the answer takes says nothing of it; tests wait for it here.
    pub after_answer: tokio_util::task::TaskTracker,
    /// The turns that the files agents export take.
    pub exports: exports::Exports,
    /// The turns that the what-ifs of the SLAs being edited take.
    pub what_ifs: what_ifs::WhatIfs,
}

impl AppState {
    /// Whether the help desk sends mail, which decides how a ticket is resolved.
    pub fn outgoing_mail(&self) -> OutgoingMail {
        match self.sender {
            Some(_) => OutgoingMail::Configured,
            None => OutgoingMail::NotConfigured,
        }
    }
}

#[cfg(test)]
impl AppState {
    pub fn for_tests(db: &PgPool) -> AppState {
        AppState {
            addon_client: crate::addons::http_client().expect("an HTTP client"),
            db: db.clone(),
            sender: Some(crate::testing::sender()),
            mail: MailStatus::default(),
            sign_in_limits: SignInLimits::for_tests(5, std::time::Duration::from_secs(15 * 60)),
            session_limits: SessionLimits::for_tests(),
            trusted_proxies: TrustedProxies::default(),
            own_origin: OwnOrigin::default(),
            identity_provider: None,
            identity_provider_activity: None,
            portal_identity_provider: None,
            clock: crate::clock::Clock::shifted(),
            asset_states: crate::asset_states::Cache::default(),
            portal_links: Some(crate::portal::LinkSender::new(
                "https://helpdesk.example.com",
                crate::testing::sender(),
            )),
            after_answer: tokio_util::task::TaskTracker::new(),
            exports: Default::default(),
            what_ifs: Default::default(),
        }
    }

    /// Waits until the work requests left running once they answered is done.
    pub async fn settle(&self) {
        self.after_answer.close();
        self.after_answer.wait().await;
        self.after_answer.reopen();
    }
}

/// All that the core serves: the API, and the built UI from `web_dir` when given, which the sites
/// of `frame_ancestors` may show in a frame.
fn app(state: AppState, web_dir: Option<&Path>, frame_ancestors: &FrameAncestors) -> Router {
    let app = match web_dir {
        Some(dir) => web::with_web(router(state), dir),
        None => router(state),
    };
    // Outermost, so that no answer leaves without them.
    browser_headers::on_every_answer(app, frame_ancestors)
}

/// Serves the API on `listen`, and the built UI from `web_dir` when given, which the sites of
/// `frame_ancestors` may show in a frame.
pub async fn serve(
    state: AppState,
    listen: SocketAddr,
    web_dir: Option<PathBuf>,
    frame_ancestors: FrameAncestors,
) -> anyhow::Result<()> {
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("binding {listen}"))?;
    let after_answer = state.after_answer.clone();
    if let Some(dir) = &web_dir {
        tracing::info!(dir = %dir.display(), "serving the UI");
    }
    let app = app(state, web_dir.as_deref(), &frame_ancestors);
    tracing::info!(%listen, "serving the HTTP API");
    // Each request carries its connection's address, which failed sign-ins are counted under.
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .context("serving the HTTP API")?;
    // The requests have answered: what they left running, such as a sign-in link the page said
    // was on its way, gets a short while to end before the process does.
    if !finish_after_answers(&after_answer, AFTER_ANSWER_LIMIT).await {
        tracing::warn!(
            left = after_answer.len(),
            "stopping before the work requests left running ended, such as sending sign-in links"
        );
    }
    Ok(())
}

/// How long a core that stops waits, once the requests under way have ended (which has no limit of
/// its own), for the work they left running after they answered.
const AFTER_ANSWER_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Takes no more work and waits up to `limit` for the work left running to end; false when some
/// is still running.
async fn finish_after_answers(
    tracker: &tokio_util::task::TaskTracker,
    limit: std::time::Duration,
) -> bool {
    tracker.close();
    tokio::time::timeout(limit, tracker.wait()).await.is_ok()
}

/// Ctrl-C, or SIGTERM where there is one: a container's stop signal.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    api_router().split_for_parts().1
}

fn api_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(with_events(ApiDoc::openapi()))
        .routes(routes!(health))
        .routes(routes!(current_session, sign_in, sign_out))
        .routes(routes!(time_left))
        .routes(routes!(change_password))
        .routes(routes!(sign_in_options))
        .merge(identity_provider::routes())
        .merge(tickets::routes())
        .merge(inbox::routes())
        .merge(directory::routes())
        .merge(customers::routes())
        .merge(imports::routes())
        .merge(catalog::routes())
        .merge(topics::routes())
        .merge(slas::routes())
        .merge(statistics::routes())
        .merge(figures_per_agent::routes())
        .merge(remote_access::routes())
        .merge(addon::routes())
        .merge(admin::routes())
        .merge(portal::routes())
        .merge(portal_identity_provider::routes())
}

pub fn router(state: AppState) -> Router {
    let (router, spec) = api_router().split_for_parts();
    let own_origin = state.own_origin.clone();
    router
        .route("/api/openapi.json", get(move || async move { Json(spec) }))
        // Last, so that it is in front of every route.
        .layer(from_fn_with_state(own_origin, own_pages::required))
        .with_state(state)
}

/// Refuses what goes by e-mail, a reply that resolves its ticket included, while the help desk sends no
/// mail: what to set, and what to do until then.
const NO_MAIL: &str = "this help desk sends no mail: whoever installs it sets HD_MAIL_FROM and \
                       HD_SMTP_URL. Until then a ticket is resolved with an internal note";

/// Refuses resolving the children of a parent with internal notes while the help desk sends mail.
const MAIL_IS_SENT: &str = "this help desk sends mail: send the solution to the children's requesters \
                            as a message, without as_note";

/// An error answered to the client; details of internal errors go to the log only.
#[derive(Debug)]
pub enum ApiError {
    Unauthorized,
    /// The request itself is malformed; the text says how.
    BadRequest(String),
    NotFound(&'static str),
    /// The request is well formed but breaks a rule; the text says which.
    Conflict(String),
    /// The agent's role does not allow the request, or it needs access to all customers, which the
    /// agent does not have, or the request is not one to answer, whoever sends it; the text says
    /// what.
    Forbidden(String),
    /// An address outside the customer's mail domains, which an agent with access to all customers
    /// registers.
    AddressOutsideDomains,
    /// A ticket is not put in Waiting without a reason, or an agreed intervention without its date
    /// or for a day that is past.
    Waiting(WaitingRefused),
    /// A ticket is not resolved without its solution, or not closed before it is resolved.
    Solution(SolutionRefused),
    /// A reply, or another message, asked for while the help desk sends no mail.
    NoMail,
    /// The children of a parent resolved with internal notes while the help desk sends mail.
    MailIsSent,
    /// An SLA, a value of the settings that go with the SLAs or a customer's own value does not
    /// change as asked.
    Sla(SlaRefused),
    /// A change with a session that the browser says another site started.
    NotFromOwnPages,
    /// Too many failed sign-ins: attempts are refused for `retry_after`.
    TooManySignIns {
        retry_after: std::time::Duration,
    },
    /// Too many sign-ins through the identity provider under way from the address: the first
    /// ends after `retry_after`.
    TooManySignInsUnderWay {
        retry_after: std::time::Duration,
    },
    /// A local password while local sign-in is off: the same answer for every account.
    LocalSignInOff,
    /// A sign-in link asked for while the deployment does not say where links lead or who sends
    /// them: the same answer for every address.
    SignInLinksUnavailable,
    /// A sign-in link asked for while the e-mail link is off: the same answer for every address.
    SignInLinksOff,
    /// An export whose turn did not come: others are being made, or read.
    TooManyExports,
    /// A what-if of an SLA whose turn did not come: others are being counted.
    TooManyWhatIfs,
    /// A what-if of an SLA given up, as it takes too long to count.
    WhatIfTooLong,
    Internal(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        ApiError::Internal(error.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut retry_after = None;
        let mut code = None;
        let mut field = None;
        let (status, error) = match self {
            ApiError::Unauthorized => (StatusCode::UNAUTHORIZED, "not signed in".to_owned()),
            ApiError::BadRequest(why) => (StatusCode::BAD_REQUEST, why),
            ApiError::NotFound(what) => (StatusCode::NOT_FOUND, format!("{what} not found")),
            ApiError::Conflict(why) => (StatusCode::CONFLICT, why),
            ApiError::Forbidden(why) => (StatusCode::FORBIDDEN, why),
            ApiError::AddressOutsideDomains => {
                code = Some(ProblemCode::AddressOutsideDomains);
                (
                    StatusCode::FORBIDDEN,
                    crate::error::Error::AddressOutsideDomains.to_string(),
                )
            }
            ApiError::Waiting(why) => {
                code = Some(match why {
                    WaitingRefused::NoReason => ProblemCode::WaitingReasonMissing,
                    WaitingRefused::NoDate => ProblemCode::AgreedDateMissing,
                    WaitingRefused::PastDate => ProblemCode::AgreedDatePast,
                    WaitingRefused::NotWaiting => ProblemCode::TicketNotWaiting,
                });
                (StatusCode::CONFLICT, why.to_string())
            }
            ApiError::Solution(why) => {
                code = Some(match why {
                    SolutionRefused::NoReply
                    | SolutionRefused::NoNote
                    | SolutionRefused::NoNoteWithoutMail => ProblemCode::SolutionMissing,
                    SolutionRefused::NotResolved => ProblemCode::TicketNotResolved,
                });
                (StatusCode::CONFLICT, why.to_string())
            }
            ApiError::NoMail => {
                code = Some(ProblemCode::MailNotConfigured);
                (StatusCode::CONFLICT, NO_MAIL.to_owned())
            }
            ApiError::MailIsSent => {
                code = Some(ProblemCode::MailConfigured);
                (StatusCode::CONFLICT, MAIL_IS_SENT.to_owned())
            }
            ApiError::Sla(why) => {
                let (what, about) = sla_refusal(&why);
                code = Some(what);
                field = about;
                (StatusCode::CONFLICT, why.to_string())
            }
            ApiError::NotFromOwnPages => {
                code = Some(ProblemCode::NotFromOwnPages);
                (
                    StatusCode::FORBIDDEN,
                    "nothing was changed, as the browser says that the request does not come from \
                     the help desk's own pages: open the help desk at its usual address and try \
                     again"
                        .to_owned(),
                )
            }
            ApiError::TooManySignIns { retry_after: wait } => {
                retry_after = Some(whole_seconds(wait));
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many failed sign-ins: try again later".to_owned(),
                )
            }
            ApiError::TooManySignInsUnderWay { retry_after: wait } => {
                retry_after = Some(whole_seconds(wait));
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    "too many sign-ins through the identity provider are under way from this \
                     address: try again later"
                        .to_owned(),
                )
            }
            ApiError::TooManyExports => {
                retry_after = Some(60);
                code = Some(ProblemCode::TooManyExports);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "other exports are being made: try again in a minute".to_owned(),
                )
            }
            ApiError::TooManyWhatIfs => {
                retry_after = Some(10);
                code = Some(ProblemCode::TooManyWhatIfs);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "how other SLAs would have gone is being counted: try again in a moment"
                        .to_owned(),
                )
            }
            ApiError::WhatIfTooLong => {
                code = Some(ProblemCode::WhatIfTooLong);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "how the SLA would have gone took too long to count: try again later, or save \
                     without it"
                        .to_owned(),
                )
            }
            ApiError::LocalSignInOff => {
                code = Some(ProblemCode::LocalSignInOff);
                (
                    StatusCode::FORBIDDEN,
                    "local sign-in is off: sign in through the identity provider".to_owned(),
                )
            }
            ApiError::SignInLinksUnavailable => {
                code = Some(ProblemCode::SignInLinksUnavailable);
                (
                    StatusCode::SERVICE_UNAVAILABLE,
                    "the help desk cannot send sign-in links: write to it by e-mail".to_owned(),
                )
            }
            ApiError::SignInLinksOff => {
                code = Some(ProblemCode::SignInLinksOff);
                (
                    StatusCode::FORBIDDEN,
                    "signing in with an e-mail link is off: sign in through the identity provider"
                        .to_owned(),
                )
            }
            ApiError::Internal(error) => {
                tracing::error!(error = format!("{error:#}"), "request failed");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal error".to_owned(),
                )
            }
        };
        let mut response = (
            status,
            Json(Problem {
                error: sentence(&error),
                code,
                field,
            }),
        )
            .into_response();
        if let Some(seconds) = retry_after {
            response
                .headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
        }
        response
    }
}

/// The code of a refusal about the SLAs, and the part of what was sent it is about, if one: see
/// [`Problem::field`].
fn sla_refusal(why: &SlaRefused) -> (ProblemCode, Option<String>) {
    let name = || Some("name".to_owned());
    let closed_days = || Some("closed_days".to_owned());
    let hours = |day: &Day| Some(format!("coverage.{}", day.name()));
    let time = |time: &PriorityTime| {
        let kind = match time.kind {
            Kind::FirstResponse => "first_response",
            Kind::Solution => "solution",
        };
        Some(format!("times.{}.{kind}", time.priority))
    };
    match why {
        SlaRefused::NameMissing => (ProblemCode::SlaNameMissing, name()),
        SlaRefused::NameTooLong => (ProblemCode::SlaNameTooLong, name()),
        SlaRefused::NameNotOnOneLine => (ProblemCode::SlaNameNotOnOneLine, name()),
        SlaRefused::NameTaken(_) => (ProblemCode::SlaNameTaken, name()),
        SlaRefused::RetiredRenamed | SlaRefused::RetiredEdited => {
            (ProblemCode::RetiredSlaChanged, None)
        }
        SlaRefused::HoursNotWritten(day) => (ProblemCode::DayHoursNotWritten, hours(day)),
        SlaRefused::ClosesBeforeItOpens(day) => (ProblemCode::DayClosesBeforeItOpens, hours(day)),
        SlaRefused::TwoIntervals(day) => (ProblemCode::DayWithTwoIntervals, hours(day)),
        SlaRefused::NoClosedDay => (ProblemCode::ClosedDayNotADay, closed_days()),
        SlaRefused::TooManyClosedDays => (ProblemCode::TooManyClosedDays, closed_days()),
        SlaRefused::TimeUnderOne(which) => (ProblemCode::SlaTimeUnderOne, time(which)),
        SlaRefused::TimeNotCounted(which, NoAnswer::NoCoverage) => {
            (ProblemCode::SlaTimeWithoutCoverage, time(which))
        }
        SlaRefused::TimeNotCounted(which, NoAnswer::TooFar) => {
            (ProblemCode::SlaTimeTooFar, time(which))
        }
        SlaRefused::InstallationTimeZone(_) => (ProblemCode::InstallationTimeZoneUnknown, None),
        SlaRefused::RetiredAsDefault => (ProblemCode::RetiredSlaAsDefault, None),
        SlaRefused::AlreadyRetired => (ProblemCode::SlaAlreadyRetired, None),
        SlaRefused::RetiringDefault => (ProblemCode::RetiringDefaultSla, None),
        SlaRefused::UnknownTimeZone => (ProblemCode::UnknownTimeZone, None),
        SlaRefused::ShareOutOfRange => (ProblemCode::ShareToRespectOutOfRange, None),
        SlaRefused::ThresholdOutOfRange => (ProblemCode::AtRiskOutOfRange, None),
    }
}

/// Whole seconds for `Retry-After`, rounded up, so that a client retrying then is not refused
/// again.
fn whole_seconds(wait: std::time::Duration) -> u64 {
    wait.as_secs() + u64::from(wait.subsec_nanos() > 0)
}

/// Every error the API answers (bad request, forbidden, conflict, not found), shown as is:
/// capitalised and ending with a full stop. No message therefore starts with a name or other
/// data, which would lose its case: "the asset mac-03 is offline", not "mac-03 is offline"; "the
/// add-on meshcentral offers no desktop on …", not "meshcentral offers …".
fn sentence(text: &str) -> String {
    let mut chars = text.trim().chars();
    let mut out: String = match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => return String::new(),
    };
    if !out.ends_with(['.', '!', '?']) {
        out.push('.');
    }
    out
}

/// The id a filter names, or `None` when it is left out or empty; `what` names it in the refusal
/// ("customer must be a customer's id").
fn optional_id(value: Option<&str>, what: &str) -> Result<Option<Uuid>, ApiError> {
    match value.map(str::trim) {
        None | Some("") => Ok(None),
        Some(id) => Uuid::parse_str(id)
            .map(Some)
            .map_err(|_| ApiError::BadRequest(format!("{what} must be a {what}'s id"))),
    }
}

/// Why a request failed, in words an agent can read.
#[derive(Serialize, ToSchema)]
pub struct Problem {
    pub error: String,
    /// What went wrong, for the UI to tell apart from other refusals with the same status; only
    /// on the answers that need it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<ProblemCode>,
    /// Which part of an SLA it is about, for the UI to say it there: `name`, `coverage.friday`,
    /// `closed_days`, `times.urgent.first_response`; only on the refusals about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

/// A refusal that whoever asked, the UI or a script, can tell apart, whatever the wording of `error`.
#[derive(Serialize, ToSchema, Debug, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum ProblemCode {
    /// A new address, outside the customer's mail domains, given to a requester by an agent
    /// without access to all customers.
    AddressOutsideDomains,
    /// A ticket moved to Waiting without a waiting reason.
    WaitingReasonMissing,
    /// A ticket waiting for an agreed intervention without the date it is agreed for.
    AgreedDateMissing,
    /// A ticket waiting for an agreed intervention on a day before today, by the installation's
    /// time zone.
    AgreedDatePast,
    /// A change asked for only if the ticket is still waiting, on one that waits no longer.
    TicketNotWaiting,
    /// A ticket moved to Resolved without its solution: a reply to its requester or, on a ticket
    /// with nobody to reply to and on any while the help desk sends no mail, an internal note.
    SolutionMissing,
    /// A reply, an announcement or a message to the requesters of a parent's children, while the help
    /// desk sends no mail.
    MailNotConfigured,
    /// The children of a parent resolved with an internal note on each, while the help desk sends mail.
    MailConfigured,
    /// A ticket closed that is not resolved.
    TicketNotResolved,
    /// An SLA with no name.
    SlaNameMissing,
    /// A name of an SLA over 100 characters.
    SlaNameTooLong,
    /// A name of an SLA on more than one line.
    SlaNameNotOnOneLine,
    /// A name that another SLA has, among those not retired.
    SlaNameTaken,
    /// A retired SLA renamed or edited.
    RetiredSlaChanged,
    /// The hours of a day of a coverage not written as hours and minutes.
    DayHoursNotWritten,
    /// Hours of a day of a coverage that do not close after they open.
    DayClosesBeforeItOpens,
    /// A day given twice in a coverage.
    DayWithTwoIntervals,
    /// A closed day not written as year, month and day, or that is no day of the calendar.
    ClosedDayNotADay,
    /// More closed days than an SLA lists.
    TooManyClosedDays,
    /// A time of an SLA of less than 1.
    SlaTimeUnderOne,
    /// A time of an SLA counted in a coverage with no hours on any day.
    SlaTimeWithoutCoverage,
    /// A time of an SLA that ends further ahead than the product counts.
    SlaTimeTooFar,
    /// What needs the installation's time zone, while the core does not know the one there is.
    InstallationTimeZoneUnknown,
    /// A retired SLA made the default.
    RetiredSlaAsDefault,
    /// An SLA retired that is retired already.
    SlaAlreadyRetired,
    /// The default SLA retired before another is made the default.
    RetiringDefaultSla,
    /// A time zone for the installation that the core's time-zone database does not have by that
    /// name.
    UnknownTimeZone,
    /// A share of deadlines to respect, the installation's or a customer's own, not from 1 to 100.
    ShareToRespectOutOfRange,
    /// A threshold for at risk, the installation's or a customer's own, not from 0 to 100.
    AtRiskOutOfRange,
    /// A change with a session that, as the browser says, does not come from the installation's
    /// own pages; on any route.
    NotFromOwnPages,
    /// A local password while local sign-in is off.
    LocalSignInOff,
    /// A sign-in link to the portal asked for while the help desk cannot send them.
    SignInLinksUnavailable,
    /// A sign-in link to the portal asked for while the e-mail link is off.
    SignInLinksOff,
    /// An export asked for while others are being made, or read, whose turn did not come in time.
    TooManyExports,
    /// What an SLA being edited would have done, asked for while others are being counted, whose turn
    /// did not come in time.
    TooManyWhatIfs,
    /// What an SLA being edited would have done, given up as it took too long to count.
    WhatIfTooLong,
}

/// The header with which the UI says that a request is one it makes on its own, such as a
/// periodic refresh, and not the agent's activity: whatever its value, the request needs a live
/// session but does not keep it open (ADR 0013).
pub const REFRESH_HEADER: &str = "hd-refresh";

/// Requires a signed-in agent, in a live session. Unless the request carries [`REFRESH_HEADER`],
/// it is the agent's activity, and starts the time without activity again.
impl FromRequestParts<AppState> for SignedIn {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let (token, activity) = session_token(parts, SESSION_COOKIE)?;
        auth::agent_for(&state.db, &token, &state.session_limits, activity)
            .await?
            .ok_or(ApiError::Unauthorized)
    }
}

/// The session token a request carries in the cookie `name`, and whether the request is the
/// person's activity or, with [`REFRESH_HEADER`], one the UI makes on its own. Unauthorized
/// without the cookie.
fn session_token(parts: &Parts, name: &str) -> Result<(String, Activity), ApiError> {
    let jar = CookieJar::from_headers(&parts.headers);
    let token = jar
        .get(name)
        .map(|cookie| cookie.value().to_owned())
        .ok_or(ApiError::Unauthorized)?;
    let activity = if parts.headers.contains_key(REFRESH_HEADER) {
        Activity::OwnRefresh
    } else {
        Activity::Person
    };
    Ok((token, activity))
}

#[derive(Serialize, ToSchema)]
struct Health {
    status: String,
}

/// Whether the core and its database are up.
#[utoipa::path(get, path = "/api/health", tag = "system",
    responses((status = OK, body = Health), (status = SERVICE_UNAVAILABLE, body = Health)))]
async fn health(State(state): State<AppState>) -> (StatusCode, Json<Health>) {
    match sqlx::query("SELECT 1").execute(&state.db).await {
        Ok(_) => (
            StatusCode::OK,
            Json(Health {
                status: "ok".into(),
            }),
        ),
        Err(error) => {
            tracing::warn!(%error, "health check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(Health {
                    status: "database unavailable".into(),
                }),
            )
        }
    }
}

#[derive(Serialize, ToSchema)]
struct Agent {
    id: Uuid,
    email: String,
    name: String,
    /// Whether the agent has a local password to sign in and change; agents created by signing
    /// in through the identity provider have none.
    has_local_password: bool,
    role_name: String,
    /// Whether the agent's role is the Administrator role.
    administrator: bool,
    /// Everything the agent's role allows beyond reading; every permission for an Administrator.
    permissions: Vec<crate::roles::Permission>,
    /// The customers the agent may see and act on: all customers, or a list of them.
    customer_access: crate::customer_access::CustomerAccessView,
}

#[derive(Deserialize, ToSchema)]
struct SignInRequest {
    email: String,
    password: String,
}

/// The signed-in agent, with what their role allows and their customer access.
#[utoipa::path(get, path = "/api/session", tag = "session",
    responses((status = OK, body = Agent), (status = UNAUTHORIZED, body = Problem)))]
async fn current_session(
    State(state): State<AppState>,
    agent: SignedIn,
) -> Result<Json<Agent>, ApiError> {
    Ok(Json(Agent {
        id: agent.id,
        permissions: agent.grant.effective(),
        administrator: agent.grant.administrator,
        customer_access: crate::customer_access::view(&state.db, &agent.customer_access).await?,
        email: agent.email,
        name: agent.name,
        has_local_password: agent.has_local_password,
        role_name: agent.role_name,
    }))
}

/// How long the session has left before it ends, in whole seconds.
#[derive(Serialize, ToSchema)]
struct TimeLeft {
    /// Until the session ends unless the agent does something, whichever tab they do it in.
    inactivity_seconds: i64,
    /// Until the session reaches its maximum from the sign-in, which nothing extends.
    maximum_seconds: i64,
}

/// How long the session has left, for the UI to warn before either limit. Asked with the header
/// `hd-refresh`, as the UI's periodic refreshes ask, it is no activity; asked without, it is, and
/// keeps the agent signed in.
#[utoipa::path(get, path = "/api/session/time-left", tag = "session",
    params(("hd-refresh" = Option<String>, Header,
        description = "Any value: a request the UI makes on its own, which is no activity")),
    responses((status = OK, body = TimeLeft), (status = UNAUTHORIZED, body = Problem)))]
async fn time_left(agent: SignedIn) -> Json<TimeLeft> {
    Json(TimeLeft {
        inactivity_seconds: agent.time_left.inactivity.whole_seconds(),
        maximum_seconds: agent.time_left.maximum.whole_seconds(),
    })
}

/// How agents can sign in, for the sign-in page.
#[derive(Serialize, ToSchema)]
struct SignInOptions {
    /// The identity provider's button, when one is configured.
    identity_provider: Option<IdentityProviderButton>,
    /// Whether agents can sign in with a local password; when not, the page offers the identity
    /// provider only.
    local_sign_in: bool,
}

#[derive(Serialize, ToSchema)]
struct IdentityProviderButton {
    /// What the button names: "Sign in with <label>".
    label: String,
}

/// How agents can sign in; asked before anyone is signed in.
#[utoipa::path(get, path = "/api/session/options", tag = "session",
    responses((status = OK, body = SignInOptions)))]
async fn sign_in_options(State(state): State<AppState>) -> Result<Json<SignInOptions>, ApiError> {
    Ok(Json(SignInOptions {
        identity_provider: state.identity_provider.as_ref().map(|provider| {
            IdentityProviderButton {
                label: provider.label().to_owned(),
            }
        }),
        local_sign_in: crate::local_sign_in::is_on(&state.db).await?,
    }))
}

#[derive(Deserialize, ToSchema)]
struct PasswordChange {
    current_password: String,
    new_password: String,
}

/// Changes the signed-in agent's password; their other sessions end. Refused (409) for an agent
/// without a local password.
///
/// A wrong current password (403) counts as a failed sign-in of the agent's account and from the
/// address, and failed sign-ins count here: past the limits the change is slowed, then refused for
/// a while (`Retry-After` says how long) without the password being checked.
#[utoipa::path(put, path = "/api/session/password", tag = "session", request_body = PasswordChange,
    responses((status = NO_CONTENT), (status = CONFLICT, body = Problem),
        (status = FORBIDDEN, body = Problem), (status = UNAUTHORIZED, body = Problem),
        (status = TOO_MANY_REQUESTS, body = Problem,
            headers(("Retry-After" = u64, description = "Seconds until attempts are accepted again")))))]
async fn change_password(
    State(state): State<AppState>,
    ClientAddress(address): ClientAddress,
    agent: SignedIn,
    Json(change): Json<PasswordChange>,
) -> Result<StatusCode, ApiError> {
    // Before the limits: there is no password to guess, so nothing is counted.
    if !agent.has_local_password {
        return Err(crate::agents::no_local_password().into());
    }
    let check = async {
        crate::agents::change_own_password(
            &state.db,
            agent.id,
            &agent.token,
            &change.current_password,
            &change.new_password,
        )
        .await
        // Not `into_anyhow`, which keeps a refusal's text only: which refusal it is decides the
        // answer below.
        .map_err(anyhow::Error::msg)
    };
    match state
        .sign_in_limits
        .guard(&state.db, &agent.email, address, check)
        .await
    {
        Ok(Guarded::Passed(())) => Ok(StatusCode::NO_CONTENT),
        Ok(Guarded::Failed) => Err(ApiError::Forbidden("the current password is wrong".into())),
        Ok(Guarded::Refused { retry_after }) => Err(ApiError::TooManySignIns { retry_after }),
        // Refused for something else than the current password, which is no failure.
        Err(error) => Err(match error.downcast::<crate::error::Error>() {
            Ok(refused) => refused.into(),
            Err(error) => ApiError::Internal(error),
        }),
    }
}

/// Signs an agent in and sets the session cookie.
///
/// Repeated failures for the e-mail or from the same address are slowed, then refused for a
/// while (`Retry-After` says how long) without the password being checked. While local sign-in is
/// off every attempt is refused before anything is checked, the same way for every account.
#[utoipa::path(post, path = "/api/session", tag = "session", request_body = SignInRequest,
    responses((status = NO_CONTENT), (status = UNAUTHORIZED, body = Problem),
        (status = FORBIDDEN, body = Problem, description = "Local sign-in is off: `code` is \
            `local_sign_in_off`, the same for every account"),
        (status = TOO_MANY_REQUESTS, body = Problem,
            headers(("Retry-After" = u64, description = "Seconds until attempts are accepted again")))))]
async fn sign_in(
    State(state): State<AppState>,
    ClientAddress(address): ClientAddress,
    jar: CookieJar,
    Json(request): Json<SignInRequest>,
) -> Result<(CookieJar, StatusCode), ApiError> {
    // Before the limits: nothing is guessed, so nothing is counted.
    if !crate::local_sign_in::is_on(&state.db).await? {
        return Err(ApiError::LocalSignInOff);
    }
    let now = state.session_limits.now();
    let check = auth::sign_in(&state.db, &request.email, &request.password, now);
    let token = match state
        .sign_in_limits
        .guard(&state.db, &request.email, address, check)
        .await
    {
        Ok(Guarded::Passed(token)) => token,
        Ok(Guarded::Failed) => return Err(ApiError::Unauthorized),
        Ok(Guarded::Refused { retry_after }) => {
            return Err(ApiError::TooManySignIns { retry_after });
        }
        // Switched off while the password was being checked.
        Err(error) if error.is::<crate::local_sign_in::Off>() => {
            return Err(ApiError::LocalSignInOff);
        }
        Err(error) => return Err(error.into()),
    };
    let cookie = session_cookie(SESSION_COOKIE, "/", token);
    Ok((jar.add(cookie), StatusCode::NO_CONTENT))
}

/// The cookie `name` that carries a session's token to the API under `path`. It has no expiry, so
/// that the browser forgets it when it closes; how long the session lasts is the core's to say
/// (ADR 0013).
fn session_cookie(name: &'static str, path: &'static str, token: String) -> Cookie<'static> {
    Cookie::build((name, token))
        .path(path)
        .http_only(true)
        .secure(true)
        .same_site(SameSite::Lax)
        .build()
}

/// What is left to do once the help desk's session has ended.
#[derive(Serialize, ToSchema)]
struct SignedOut {
    /// Where to send the browser for the identity provider to end its session too, which then
    /// sends it back to the sign-in page: for a live session opened through a provider that
    /// offers it. Null otherwise, and when the provider cannot be reached.
    identity_provider_sign_out: Option<String>,
}

/// Signs the agent out of the help desk, and says where the browser goes to sign out of the
/// identity provider too.
#[utoipa::path(delete, path = "/api/session", tag = "session",
    responses((status = OK, body = SignedOut)))]
async fn sign_out(
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, Json<SignedOut>), ApiError> {
    let mut identity_provider_sign_out = None;
    if let Some(cookie) = jar.get(SESSION_COOKIE)
        && let Some(id_token) =
            auth::sign_out(&state.db, cookie.value(), &state.session_limits).await?
    {
        identity_provider_sign_out = identity_provider::sign_out(&state, &id_token).await;
    }
    Ok((
        jar.remove(Cookie::build(SESSION_COOKIE).path("/")),
        Json(SignedOut {
            identity_provider_sign_out,
        }),
    ))
}

impl From<crate::error::Error> for ApiError {
    fn from(error: crate::error::Error) -> Self {
        match error {
            crate::error::Error::NotFound(what) => ApiError::NotFound(what),
            crate::error::Error::Rule(why) => ApiError::Conflict(why),
            crate::error::Error::Forbidden(why) => ApiError::Forbidden(why),
            crate::error::Error::AddressOutsideDomains => ApiError::AddressOutsideDomains,
            crate::error::Error::Waiting(why) => ApiError::Waiting(why),
            crate::error::Error::Solution(why) => ApiError::Solution(why),
            crate::error::Error::Sla(why) => ApiError::Sla(why),
            crate::error::Error::SessionEnded => ApiError::Unauthorized,
            crate::error::Error::Internal(error) => ApiError::Internal(error),
        }
    }
}

#[cfg(test)]
pub mod tests;
