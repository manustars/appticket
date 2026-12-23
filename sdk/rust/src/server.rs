//! Endpoints for axum (feature `axum`) that check the core's signature before the add-on's
//! handler runs, in six routers:
//!
//! - [`events_router`], `POST /events`, which parses each delivery's envelope;
//! - [`live_details_router`], `GET /assets/{reference}`, which answers the live details of an
//!   asset, and [`typed_live_details_router`], the same with typed values (ADR 0018);
//! - [`remote_access_router`], for an add-on that offers remote access in place of the one before:
//!   the same `GET /assets/{reference}`, with the remote access offered, and `POST
//!   /assets/{reference}/remote-access`, which answers the core's requests for a link; and
//!   [`typed_remote_access_router`], the same with typed values;
//! - [`asset_states_router`], `GET /assets`, for an add-on that offers the bulk read of its asset
//!   states, which answers the state of every asset it supplies or is linked to.
//!
//! Merge the events router with one of the four that answer live details to serve both, and with
//! the router of asset states to offer the bulk read. The routers of live details answer 500, with
//! why in the log, rather than send live details that the core would refuse as a whole
//! ([`TypedDetails::answer`]).
//!
//! The core waits at most 10 seconds for an event's answer and delivers one event at a time, so a
//! handler that has slow work to do should start it in the background and return at once. It
//! waits 2 seconds for live details and 5 for the asset states, so a handler should answer from
//! what it already knows, and 10 seconds for a link.

use std::future::Future;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path},
    http::{HeaderMap, StatusCode, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use serde::{Deserialize, Serialize};

use crate::asset_states::{self, Entry};
use crate::events::{Envelope, HEADER_SIGNATURE, HEADER_TIMESTAMP};
use crate::live_details::{LiveDetails, TypedDetails};
use crate::remote_access::{LinkAnswer, LinkRequest, Offering, Refusal, View};
use crate::signature::{SIGNED_BULK_READ, Verifier, VerifyError, signed_link_request, signed_read};

/// What a handler returns when it could not take an event: the core delivers it again later.
/// From a handler of live details: the core shows them as unavailable. From a handler of
/// requests for a link: the router answers 503, which the core records as the add-on's failure.
/// The router logs it, so it must not quote a link.
pub type HandlerError = Box<dyn std::error::Error + Send + Sync>;

/// A router with `GET /assets/{reference}`. Each read reaches `handler`, with the reference
/// decoded, only after its signature (over [`signed_read`] of that reference) and timestamp
/// check out. Answers:
///
/// - 200 with the live details the handler gives;
/// - 404 when it gives none, for a reference the add-on does not know: agents see the details
///   as unavailable;
/// - 401 when the signature or the timestamp is wrong;
/// - 503 when the handler failed: agents see the details as unavailable;
/// - 500 when the live details break the contract, as more than 40 fields, which the core would
///   refuse as a whole: agents see them as unavailable, and the log says why.
pub fn live_details_router<H, F>(verifier: Verifier, handler: H) -> Router
where
    H: Fn(String) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Option<LiveDetails>, HandlerError>> + Send + 'static,
{
    Router::new().route("/assets/{reference}", details_route(verifier, handler))
}

/// [`live_details_router`] for an add-on that gives typed values (ADR 0018): the handler gives
/// [`TypedDetails`], answered as [`live_details_router`] answers live details.
///
/// ```no_run
/// # fn example(event_secret: String) -> axum::Router {
/// use hd_addon_sdk::Verifier;
/// use hd_addon_sdk::live_details::{
///     DetailState, Label, Measure, Problem, ProblemState, StandardMeasure, TypedDetails, Unit,
///     in_english,
/// };
/// use hd_addon_sdk::server::typed_live_details_router;
///
/// typed_live_details_router(Verifier::new(event_secret), |reference: String| async move {
///     // Answer within 2 seconds, from what the add-on already knows.
///     let disk = Label::from([
///         ("en".to_owned(), "Disk C:".to_owned()),
///         ("it".to_owned(), "Disco C:".to_owned()),
///     ]);
///     Ok(Some(
///         TypedDetails::new(DetailState::Warning)
///             .problem(
///                 Problem::new("Less than 10% free on C:", ProblemState::Warning)
///                     .severity("Warning"),
///             )
///             .measure(
///                 Measure::new(in_english("CPU"), 12.5, Unit::Percent)
///                     .standard_measure(StandardMeasure::cpu()),
///             )
///             .measure(
///                 Measure::new(disk, 461_708_984_320.0, Unit::Bytes)
///                     .max(511_101_108_224.0)
///                     .state(DetailState::Warning)
///                     .standard_measure(StandardMeasure::volume("C:\\")),
///             ),
///     ))
/// })
/// # }
/// ```
pub fn typed_live_details_router<H, F>(verifier: Verifier, handler: H) -> Router
where
    H: Fn(String) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Option<TypedDetails>, HandlerError>> + Send + 'static,
{
    Router::new().route("/assets/{reference}", details_route(verifier, handler))
}

/// A router for an add-on that offers remote access (see [`crate::remote_access`]), in place of
/// [`live_details_router`]: `GET /assets/{reference}` answers the core's reads with what `details`
/// gives, live details and the remote access offered on the asset, as [`live_details_router`]
/// does; `POST /assets/{reference}/remote-access` answers the core's requests for a link. Each
/// request for a link reaches `link`, with the reference decoded and the request parsed, only
/// after its signature (over [`signed_link_request`] of that reference and the raw body) and
/// timestamp check out. Answers:
///
/// - 200 with the link the handler gives;
/// - 409 with the reason it refuses, as `{"refused": "offline"}`; also, without asking the
///   handler, for a view the SDK does not know, which the add-on cannot have offered;
/// - 401 when the signature or the timestamp is wrong;
/// - 400 when the body is not a request for a link;
/// - 503 when the handler failed: the core records the add-on's failure and the agent reads that
///   the core's log says why. The error is logged: it must not quote the link.
///
/// The core waits [`crate::remote_access::TIMEOUT`] for the link, so a handler gives up on its
/// system before then.
///
/// ```no_run
/// # fn example(event_secret: String) -> axum::Router {
/// use hd_addon_sdk::Verifier;
/// use hd_addon_sdk::live_details::{DetailState, LiveDetails};
/// use hd_addon_sdk::remote_access::{
///     LinkAnswer, LinkRequest, Offering, Refusal, RemoteAccess, RemoteLink, View,
/// };
/// use hd_addon_sdk::server::{events_router, remote_access_router};
///
/// let verifier = Verifier::new(event_secret);
/// events_router(verifier.clone(), |_envelope| async { Ok(()) }).merge(remote_access_router(
///     verifier,
///     |reference: String| async move {
///         // Answer within 2 seconds, from what the add-on already knows.
///         Ok(Some(Offering {
///             details: LiveDetails { state: DetailState::Ok, fields: vec![], links: vec![] },
///             remote_access: Some(RemoteAccess { views: vec![View::Desktop], online: true }),
///         }))
///     },
///     |reference: String, request: LinkRequest| async move {
///         if request.view != View::Desktop {
///             return Ok(LinkAnswer::Refused(Refusal::NotOffered));
///         }
///         // Made in the add-on's system for that device and view, labelled with
///         // request.agent_name, within 10 seconds.
///         let ends_at = time::OffsetDateTime::now_utc() + time::Duration::minutes(60);
///         Ok(LinkAnswer::Link(RemoteLink::new(
///             "https://mesh.example.com/sharing?c=…",
///             ends_at,
///             "a1b2c3",
///         )))
///     },
/// ))
/// # }
/// ```
pub fn remote_access_router<D, DF, L, LF>(verifier: Verifier, details: D, link: L) -> Router
where
    D: Fn(String) -> DF + Clone + Send + Sync + 'static,
    DF: Future<Output = Result<Option<Offering>, HandlerError>> + Send + 'static,
    L: Fn(String, LinkRequest) -> LF + Clone + Send + Sync + 'static,
    LF: Future<Output = Result<LinkAnswer, HandlerError>> + Send + 'static,
{
    remote_access_routes(verifier, details, link)
}

/// [`remote_access_router`] for an add-on that gives typed values (ADR 0018): `details` gives
/// [`TypedDetails`], with the remote access offered on the asset
/// ([`TypedDetails::remote_access`]), answered as [`remote_access_router`] answers an offering.
pub fn typed_remote_access_router<D, DF, L, LF>(verifier: Verifier, details: D, link: L) -> Router
where
    D: Fn(String) -> DF + Clone + Send + Sync + 'static,
    DF: Future<Output = Result<Option<TypedDetails>, HandlerError>> + Send + 'static,
    L: Fn(String, LinkRequest) -> LF + Clone + Send + Sync + 'static,
    LF: Future<Output = Result<LinkAnswer, HandlerError>> + Send + 'static,
{
    remote_access_routes(verifier, details, link)
}

/// The routes of both routers of remote access, whose handler of reads gives what converts into
/// [`TypedDetails`].
fn remote_access_routes<D, DF, A, L, LF>(verifier: Verifier, details: D, link: L) -> Router
where
    D: Fn(String) -> DF + Clone + Send + Sync + 'static,
    DF: Future<Output = Result<Option<A>, HandlerError>> + Send + 'static,
    A: Into<TypedDetails>,
    L: Fn(String, LinkRequest) -> LF + Clone + Send + Sync + 'static,
    LF: Future<Output = Result<LinkAnswer, HandlerError>> + Send + 'static,
{
    Router::new()
        .route(
            "/assets/{reference}",
            details_route(verifier.clone(), details),
        )
        .route(
            "/assets/{reference}/remote-access",
            link_route(verifier, link),
        )
}

/// A router with `GET /assets`, the core's bulk read of asset states (see
/// [`crate::asset_states`]), for an add-on that offers it: merge it with the router that answers
/// its live details. Each read reaches `handler` only after its signature (over
/// [`SIGNED_BULK_READ`]) and timestamp check out. Answers:
///
/// - 200 with `{"assets": [...]}`, the entries the handler gives;
/// - 401 when the signature or the timestamp is wrong;
/// - 503 when the handler failed: its assets have no state from the add-on in the list;
/// - 500 when the entries break the contract, which the core would refuse as a whole (see
///   [`crate::asset_states`]), with the reason in the log: its assets have no state from the
///   add-on in the list.
///
/// Until the add-on knows the state of its assets, as before its first read of its system, the
/// handler returns `Ok(vec![])`: the core shows its assets as no answer, which is honest and ranks
/// above ok in the asset state. Return `Err` only for a real fault: the core then shows no state
/// from the add-on at all.
///
/// An add-on that does not merge it answers the core's bulk read 404, and keeps working as before.
/// The core waits [`crate::asset_states::TIMEOUT`] for the answer, so a handler answers from what
/// the add-on already knows.
///
/// ```no_run
/// # fn example(event_secret: String) -> axum::Router {
/// use hd_addon_sdk::Verifier;
/// use hd_addon_sdk::asset_states::Entry;
/// use hd_addon_sdk::live_details::{DetailState, Label, in_english};
/// use hd_addon_sdk::server::{asset_states_router, events_router, live_details_router};
///
/// let verifier = Verifier::new(event_secret);
/// events_router(verifier.clone(), |_envelope| async { Ok(()) })
///     .merge(live_details_router(verifier.clone(), |_reference: String| async {
///         Ok(None)
///     }))
///     .merge(asset_states_router(verifier, || async {
///         // Every asset the add-on supplies or is linked to, within 5 seconds, from what it
///         // already knows.
///         Ok(vec![
///             Entry {
///                 reference: "host-1042".into(),
///                 state: DetailState::Problem,
///                 summary: Some(Label::from([
///                     ("en".to_owned(), "2 problems, severity High".to_owned()),
///                     ("it".to_owned(), "2 problemi, gravità Alta".to_owned()),
///                 ])),
///                 remote_access: None,
///             },
///             Entry {
///                 reference: "host-1043".into(),
///                 state: DetailState::Ok,
///                 summary: Some(in_english("no problems")),
///                 remote_access: None,
///             },
///         ])
///     }))
/// # }
/// ```
pub fn asset_states_router<H, F>(verifier: Verifier, handler: H) -> Router
where
    H: Fn() -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Vec<Entry>, HandlerError>> + Send + 'static,
{
    Router::new().route(
        "/assets",
        get(move |headers: HeaderMap| {
            let verifier = verifier.clone();
            let handler = handler.clone();
            async move {
                if let Err(why) = verify(&verifier, &headers, SIGNED_BULK_READ.as_bytes()) {
                    tracing::warn!(%why, "refused a bulk read of asset states");
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let assets = match handler().await {
                    Ok(assets) => assets,
                    Err(error) => {
                        tracing::warn!(error, "could not give the asset states");
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                };
                match asset_states::answer(assets) {
                    Ok(body) => ([(CONTENT_TYPE, "application/json")], body).into_response(),
                    Err(why) => {
                        tracing::warn!(
                            why,
                            "did not answer the asset states, which break the contract: the core \
                             would refuse them as a whole (sdk/README.md, \"Asset states\")"
                        );
                        StatusCode::INTERNAL_SERVER_ERROR.into_response()
                    }
                }
            }
        }),
    )
}

/// `POST /assets/{reference}/remote-access`: each request for a link reaches `handler`, with the
/// reference decoded and the request parsed, only after its signature and timestamp check out,
/// and what it gives is answered as [`remote_access_router`] says.
fn link_route<H, F>(verifier: Verifier, handler: H) -> MethodRouter
where
    H: Fn(String, LinkRequest) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<LinkAnswer, HandlerError>> + Send + 'static,
{
    /// A view by name, the SDK's or another a newer core may name.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum ViewInput {
        Known(View),
        Unknown(String),
    }

    #[derive(Deserialize)]
    struct LinkRequestInput {
        view: ViewInput,
        agent_name: String,
    }

    /// The body of a 409.
    #[derive(Serialize)]
    struct Refused {
        refused: Refusal,
    }

    fn refused(refusal: Refusal) -> Response {
        (StatusCode::CONFLICT, Json(Refused { refused: refusal })).into_response()
    }

    post(
        move |Path(reference): Path<String>, headers: HeaderMap, body: Bytes| {
            let verifier = verifier.clone();
            let handler = handler.clone();
            async move {
                if let Err(why) =
                    verify(&verifier, &headers, &signed_link_request(&reference, &body))
                {
                    tracing::warn!(%why, "refused a request for a link");
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let request: LinkRequestInput = match serde_json::from_slice(&body) {
                    Ok(request) => request,
                    Err(error) => {
                        tracing::warn!(%error, "refused a request for a link that is not one");
                        return StatusCode::BAD_REQUEST.into_response();
                    }
                };
                let view = match request.view {
                    ViewInput::Known(view) => view,
                    ViewInput::Unknown(view) => {
                        tracing::warn!(%reference, view,
                            "refused a request for a link to a view the add-on does not know");
                        return refused(Refusal::NotOffered);
                    }
                };
                let request = LinkRequest {
                    view,
                    agent_name: request.agent_name,
                };
                match handler(reference.clone(), request).await {
                    Ok(LinkAnswer::Link(link)) => Json(link).into_response(),
                    Ok(LinkAnswer::Refused(refusal)) => refused(refusal),
                    Err(error) => {
                        tracing::warn!(%reference, error, "could not give a link");
                        StatusCode::SERVICE_UNAVAILABLE.into_response()
                    }
                }
            }
        },
    )
}

/// `GET /assets/{reference}`: each read reaches `handler`, with the reference decoded, only after
/// its signature and timestamp check out, and what it gives is answered as JSON, unless the core
/// would refuse it as a whole ([`TypedDetails::answer`]): then 500, with why in the log.
fn details_route<H, F, D>(verifier: Verifier, handler: H) -> MethodRouter
where
    H: Fn(String) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Option<D>, HandlerError>> + Send + 'static,
    D: Into<TypedDetails>,
{
    get(move |Path(reference): Path<String>, headers: HeaderMap| {
        let verifier = verifier.clone();
        let handler = handler.clone();
        async move {
            if let Err(why) = verify(&verifier, &headers, signed_read(&reference).as_bytes()) {
                tracing::warn!(%why, "refused a read of live details");
                return StatusCode::UNAUTHORIZED.into_response();
            }
            let answer: Response = match handler(reference.clone()).await {
                Ok(Some(details)) => match details.into().answer() {
                    Ok(body) => ([(CONTENT_TYPE, "application/json")], body).into_response(),
                    Err(why) => {
                        tracing::warn!(
                            %reference,
                            %why,
                            "did not answer live details that break the contract: the core \
                             would refuse them as a whole (sdk/README.md, \"Live details\")"
                        );
                        StatusCode::INTERNAL_SERVER_ERROR.into_response()
                    }
                },
                Ok(None) => StatusCode::NOT_FOUND.into_response(),
                Err(error) => {
                    tracing::warn!(%reference, error, "could not give live details");
                    StatusCode::SERVICE_UNAVAILABLE.into_response()
                }
            };
            answer
        }
    })
}

/// Checks a request of the core against its `hd-timestamp` and `hd-signature` headers, over what
/// the core signed.
fn verify(verifier: &Verifier, headers: &HeaderMap, signed: &[u8]) -> Result<(), VerifyError> {
    let header = |name| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    };
    verifier.verify(header(HEADER_TIMESTAMP), header(HEADER_SIGNATURE), signed)
}

/// The largest event the events router takes, 8 MiB. The core keeps at most 1 MiB of an e-mail's
/// text, and a character of it takes at most six bytes in JSON.
const MAX_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// A router with `POST /events`. Each event reaches `handler` only after its signature and
/// timestamp check out, so its body can be trusted. Answers:
///
/// - 204 when the handler took the event;
/// - 401 when the signature or the timestamp is wrong;
/// - 400 when the body is not an envelope;
/// - 413 when it is over 8 MiB;
/// - 503 when the handler failed, so that the core retries.
pub fn events_router<H, F>(verifier: Verifier, handler: H) -> Router
where
    H: Fn(Envelope) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<(), HandlerError>> + Send + 'static,
{
    Router::new().route(
        "/events",
        post(move |headers: HeaderMap, body: Bytes| {
            let verifier = verifier.clone();
            let handler = handler.clone();
            async move {
                if let Err(why) = verify(&verifier, &headers, &body) {
                    tracing::warn!(%why, "refused an event");
                    return StatusCode::UNAUTHORIZED;
                }
                let envelope: Envelope = match serde_json::from_slice(&body) {
                    Ok(envelope) => envelope,
                    Err(error) => {
                        tracing::warn!(%error, "refused an event that is not an envelope");
                        return StatusCode::BAD_REQUEST;
                    }
                };
                let id = envelope.id;
                match handler(envelope).await {
                    Ok(()) => StatusCode::NO_CONTENT,
                    Err(error) => {
                        tracing::warn!(event = %id, error, "could not take an event");
                        StatusCode::SERVICE_UNAVAILABLE
                    }
                }
            }
        })
        .layer(DefaultBodyLimit::max(MAX_EVENT_BYTES)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_access::{LinkAnswer, LinkRequest};
    use crate::signature::{sign, signed_link_request, signed_read};
    use axum::body::Body;
    use axum::http::Request;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, UNIX_EPOCH};
    use tower::ServiceExt;

    const SECRET: &str = "a secret shared with the core";
    const NOW: u64 = 1_795_000_000;

    fn request(timestamp: u64, signature: &str, body: &'static str) -> Request<Body> {
        Request::post("/events")
            .header("content-type", "application/json")
            .header(HEADER_TIMESTAMP, timestamp.to_string())
            .header(HEADER_SIGNATURE, signature)
            .body(Body::from(body))
            .unwrap()
    }

    #[tokio::test]
    async fn only_verified_envelopes_reach_the_handler() {
        let seen: Arc<Mutex<Vec<Envelope>>> = Arc::default();
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let app = events_router(verifier, {
            let seen = seen.clone();
            move |envelope| {
                let seen = seen.clone();
                async move {
                    if envelope.kind == "fail" {
                        return Err("busy".into());
                    }
                    seen.lock().unwrap().push(envelope);
                    Ok(())
                }
            }
        });
        let body = r#"{"id":"6f1c2c1e-8d2a-4c4f-9a43-0d5b8f6e2a10","kind":"ticket.opened","created_at":"2026-11-21T09:00:00Z","data":{"ticket_number":3}}"#;
        let status = |req: Request<Body>| {
            let app = app.clone();
            async move { app.oneshot(req).await.unwrap().status() }
        };

        assert_eq!(
            status(request(NOW, &sign(SECRET, NOW, body.as_bytes()), body)).await,
            StatusCode::NO_CONTENT
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert_eq!(
            status(request(NOW, &sign("wrong", NOW, body.as_bytes()), body)).await,
            StatusCode::UNAUTHORIZED
        );
        let old = NOW - 600;
        assert_eq!(
            status(request(old, &sign(SECRET, old, body.as_bytes()), body)).await,
            StatusCode::UNAUTHORIZED
        );
        let junk = "not json";
        assert_eq!(
            status(request(NOW, &sign(SECRET, NOW, junk.as_bytes()), junk)).await,
            StatusCode::BAD_REQUEST
        );
        let failing = r#"{"id":"6f1c2c1e-8d2a-4c4f-9a43-0d5b8f6e2a11","kind":"fail","created_at":"2026-11-21T09:00:00Z"}"#;
        assert_eq!(
            status(request(
                NOW,
                &sign(SECRET, NOW, failing.as_bytes()),
                failing
            ))
            .await,
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    fn read(reference_path: &str, timestamp: u64, signature: &str) -> Request<Body> {
        Request::get(format!("/assets/{reference_path}"))
            .header(HEADER_TIMESTAMP, timestamp.to_string())
            .header(HEADER_SIGNATURE, signature)
            .body(Body::empty())
            .unwrap()
    }

    fn link_request(
        reference_path: &str,
        timestamp: u64,
        signature: &str,
        body: &str,
    ) -> Request<Body> {
        Request::post(format!("/assets/{reference_path}/remote-access"))
            .header("content-type", "application/json")
            .header(HEADER_TIMESTAMP, timestamp.to_string())
            .header(HEADER_SIGNATURE, signature)
            .body(Body::from(body.to_owned()))
            .unwrap()
    }

    /// The signature the core sends at `NOW` with its request for a link with `body` for
    /// `reference`.
    fn signed_link(reference: &str, body: &str) -> String {
        sign(
            SECRET,
            NOW,
            &signed_link_request(reference, body.as_bytes()),
        )
    }

    /// The core's read reaches the handler with the reference decoded only when it is signed
    /// for that reference; the handler's live details are answered as JSON, none as 404 and a
    /// failure as 503, which the core shows as unavailable.
    #[tokio::test]
    async fn only_signed_reads_reach_the_handler() {
        use crate::live_details::{DetailState, Field, LiveDetails, in_english};
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let app = live_details_router(verifier, |reference: String| async move {
            match reference.as_str() {
                "host 10/42" => Ok(Some(LiveDetails {
                    state: DetailState::Ok,
                    fields: vec![Field::new(in_english("Uptime"), "12 days")],
                    links: vec![],
                })),
                "busy" => Err("the monitoring system is down".into()),
                _ => Ok(None),
            }
        });
        let answer = |req: Request<Body>| {
            let app = app.clone();
            async move {
                let response = app.oneshot(req).await.unwrap();
                let status = response.status();
                let body = axum::body::to_bytes(response.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, body)
            }
        };
        let signed = |reference: &str| sign(SECRET, NOW, signed_read(reference).as_bytes());

        let (status, body) = answer(read("host%2010%2F42", NOW, &signed("host 10/42"))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"state": "ok", "fields": [{"label": {"en": "Uptime"},
                "value": "12 days"}], "links": []})
        );
        assert_eq!(
            answer(read("host%2010%2F42", NOW, &signed("host-7")))
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "signed for another reference"
        );
        assert_eq!(
            answer(read(
                "host%2010%2F42",
                NOW - 600,
                &sign(SECRET, NOW - 600, signed_read("host 10/42").as_bytes())
            ))
            .await
            .0,
            StatusCode::UNAUTHORIZED,
            "stale"
        );
        assert_eq!(
            answer(read("host-7", NOW, &signed("host-7"))).await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            answer(read("busy", NOW, &signed("busy"))).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    /// A router of remote access on the reads and requests of a test: the reads offer the
    /// desktop and the terminal of `node//pc 42`, online, and nothing on `printer-3`, which the
    /// add-on reaches without offering remote access; the requests for a link are answered by
    /// reference, and the ones that reach the handler are kept.
    fn remote_access_app(asked: Arc<Mutex<Vec<(String, LinkRequest)>>>) -> Router {
        use crate::live_details::{DetailState, LiveDetails};
        use crate::remote_access::{Offering, Refusal, RemoteAccess, RemoteLink, View};
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let details = |state| LiveDetails {
            state,
            fields: vec![],
            links: vec![],
        };
        remote_access_router(
            verifier,
            move |reference: String| async move {
                Ok(match reference.as_str() {
                    "node//pc 42" => Some(Offering {
                        details: details(DetailState::Ok),
                        remote_access: Some(RemoteAccess {
                            views: vec![View::Desktop, View::Terminal],
                            online: true,
                        }),
                    }),
                    "printer-3" => Some(Offering {
                        details: details(DetailState::Warning),
                        remote_access: None,
                    }),
                    _ => None,
                })
            },
            move |reference: String, request: LinkRequest| {
                asked.lock().unwrap().push((reference.clone(), request));
                async move {
                    match reference.as_str() {
                        "node//pc 42" => Ok(LinkAnswer::Link(RemoteLink::new(
                            "https://mesh.example.com/sharing?c=a1b2",
                            time::OffsetDateTime::from_unix_timestamp(NOW as i64 + 3600).unwrap(),
                            "share-a1b2c3",
                        ))),
                        "pc-offline" => Ok(LinkAnswer::Refused(Refusal::Offline)),
                        "pc-no-rights" => Ok(LinkAnswer::Refused(Refusal::NoRights)),
                        "busy" => Err("MeshCentral did not answer".into()),
                        _ => Ok(LinkAnswer::Refused(Refusal::NotOffered)),
                    }
                }
            },
        )
    }

    async fn answered(app: &Router, request: Request<Body>) -> (StatusCode, serde_json::Value) {
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (
            status,
            serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
        )
    }

    /// The core's request for a link reaches the handler, with the reference decoded and the view
    /// and agent's name parsed, only when it is signed for that reference and that body; the
    /// handler's link is answered as 200 with its URL, end and identifier, its refusal as 409
    /// with the reason, and its failure as 503, which the core records as the add-on's failure.
    #[tokio::test]
    async fn only_signed_requests_for_a_link_reach_the_handler() {
        use crate::remote_access::View;
        use serde_json::json;
        let asked: Arc<Mutex<Vec<(String, LinkRequest)>>> = Arc::default();
        let app = remote_access_app(asked.clone());
        let desktop = r#"{"view":"desktop","agent_name":"Marco Bellini"}"#;
        let ask = |path: &str, reference: &str, body: &'static str| {
            link_request(path, NOW, &signed_link(reference, body), body)
        };

        assert_eq!(
            answered(&app, ask("node%2F%2Fpc%2042", "node//pc 42", desktop)).await,
            (
                StatusCode::OK,
                json!({"url": "https://mesh.example.com/sharing?c=a1b2",
                       "ends_at": "2026-11-18T12:06:40Z", "id": "share-a1b2c3"})
            )
        );
        assert_eq!(
            asked.lock().unwrap().as_slice(),
            [(
                "node//pc 42".to_owned(),
                LinkRequest {
                    view: View::Desktop,
                    agent_name: "Marco Bellini".into()
                }
            )]
        );
        for (reference, refused) in [
            ("pc-offline", "offline"),
            ("pc-no-rights", "no_rights"),
            ("printer-3", "not_offered"),
        ] {
            assert_eq!(
                answered(&app, ask(reference, reference, desktop)).await,
                (StatusCode::CONFLICT, json!({"refused": refused})),
                "{reference}"
            );
        }
        assert_eq!(
            answered(&app, ask("busy", "busy", desktop)).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
        let reached = asked.lock().unwrap().len();

        let terminal = r#"{"view":"terminal","agent_name":"Marco Bellini"}"#;
        for (why, request) in [
            (
                "signed for another reference",
                ask("node%2F%2Fpc%2042", "pc-offline", desktop),
            ),
            (
                "signed for another body",
                link_request(
                    "node%2F%2Fpc%2042",
                    NOW,
                    &signed_link("node//pc 42", terminal),
                    desktop,
                ),
            ),
            (
                "signed as a read",
                link_request(
                    "node%2F%2Fpc%2042",
                    NOW,
                    &sign(SECRET, NOW, signed_read("node//pc 42").as_bytes()),
                    desktop,
                ),
            ),
            (
                "stale",
                link_request(
                    "node%2F%2Fpc%2042",
                    NOW - 600,
                    &sign(
                        SECRET,
                        NOW - 600,
                        &signed_link_request("node//pc 42", desktop.as_bytes()),
                    ),
                    desktop,
                ),
            ),
        ] {
            assert_eq!(
                answered(&app, request).await.0,
                StatusCode::UNAUTHORIZED,
                "{why}"
            );
        }
        assert_eq!(
            answered(&app, ask("node%2F%2Fpc%2042", "node//pc 42", "not json"))
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            answered(
                &app,
                ask("node%2F%2Fpc%2042", "node//pc 42", r#"{"view":"desktop"}"#)
            )
            .await
            .0,
            StatusCode::BAD_REQUEST,
            "no agent's name"
        );
        assert_eq!(
            answered(
                &app,
                ask(
                    "node%2F%2Fpc%2042",
                    "node//pc 42",
                    r#"{"view":"printer","agent_name":"Marco Bellini"}"#
                )
            )
            .await,
            (StatusCode::CONFLICT, json!({"refused": "not_offered"})),
            "a view this add-on cannot know it offered"
        );
        assert_eq!(
            asked.lock().unwrap().len(),
            reached,
            "none of these reached the handler"
        );
    }

    /// The same router answers the core's reads with the live details and the remote access
    /// offered on the asset, nothing of it for an asset the add-on offers none on, and 404 for a
    /// reference it does not know, after checking the signature as for live details alone.
    #[tokio::test]
    async fn the_router_of_remote_access_answers_reads_with_what_it_offers() {
        use serde_json::json;
        let app = remote_access_app(Arc::default());
        let signed = |reference: &str| sign(SECRET, NOW, signed_read(reference).as_bytes());

        assert_eq!(
            answered(&app, read("node%2F%2Fpc%2042", NOW, &signed("node//pc 42"))).await,
            (
                StatusCode::OK,
                json!({"state": "ok", "fields": [], "links": [],
                       "remote_access": {"views": ["desktop", "terminal"], "online": true}})
            )
        );
        assert_eq!(
            answered(&app, read("printer-3", NOW, &signed("printer-3"))).await,
            (
                StatusCode::OK,
                json!({"state": "warning", "fields": [], "links": []})
            )
        );
        assert_eq!(
            answered(&app, read("host-7", NOW, &signed("host-7")))
                .await
                .0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            answered(&app, read("node%2F%2Fpc%2042", NOW, &signed("printer-3")))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }

    fn bulk_read(timestamp: u64, signature: Option<&str>) -> Request<Body> {
        let request = Request::get("/assets").header(HEADER_TIMESTAMP, timestamp.to_string());
        match signature {
            Some(signature) => request.header(HEADER_SIGNATURE, signature),
            None => request,
        }
        .body(Body::empty())
        .unwrap()
    }

    /// A router of asset states whose handler counts the reads that reach it and gives `entries`.
    fn asset_states_app(
        reached: Arc<Mutex<usize>>,
        entries: impl Fn() -> Result<Vec<Entry>, HandlerError> + Clone + Send + Sync + 'static,
    ) -> Router {
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        asset_states_router(verifier, move || {
            *reached.lock().unwrap() += 1;
            let entries = entries.clone();
            async move { entries() }
        })
    }

    /// The core's bulk read reaches the handler only when it is signed over `GET /assets`; the
    /// handler's entries are answered as `{"assets": [...]}`, each summary a label as in live
    /// details, and its failure as 503, which gives its assets no state from the add-on.
    #[tokio::test]
    async fn only_signed_bulk_reads_reach_the_handler() {
        use crate::live_details::{DetailState, Label, in_english};
        use crate::remote_access::{RemoteAccess, View};
        use serde_json::json;
        let reached: Arc<Mutex<usize>> = Arc::default();
        let app = asset_states_app(reached.clone(), || {
            Ok(vec![
                Entry {
                    reference: "node//pc 42".into(),
                    state: DetailState::Problem,
                    summary: Some(Label::from([
                        ("en".to_owned(), "2 problems, severity High".to_owned()),
                        ("it".to_owned(), "2 problemi, gravità Alta".to_owned()),
                    ])),
                    remote_access: Some(RemoteAccess {
                        views: vec![View::Desktop],
                        online: true,
                    }),
                },
                Entry {
                    reference: "printer-3".into(),
                    state: DetailState::Ok,
                    summary: Some(in_english("online for 3 days")),
                    remote_access: None,
                },
                Entry {
                    reference: "host-7".into(),
                    state: DetailState::Warning,
                    summary: None,
                    remote_access: None,
                },
            ])
        });
        // What the core signs (core/src/addons.rs `send_signed`), written out rather than taken
        // from SIGNED_BULK_READ, which the router checks with.
        let signed = sign(SECRET, NOW, b"GET /assets");

        assert_eq!(
            answered(&app, bulk_read(NOW, Some(&signed))).await,
            (
                StatusCode::OK,
                json!({"assets": [
                    {"reference": "node//pc 42", "state": "problem",
                     "summary": {"en": "2 problems, severity High",
                                 "it": "2 problemi, gravità Alta"},
                     "remote_access": {"views": ["desktop"], "online": true}},
                    {"reference": "printer-3", "state": "ok",
                     "summary": {"en": "online for 3 days"}},
                    {"reference": "host-7", "state": "warning"}
                ]})
            )
        );
        assert_eq!(*reached.lock().unwrap(), 1);

        for (why, request) in [
            ("unsigned", bulk_read(NOW, None)),
            (
                "another secret",
                bulk_read(
                    NOW,
                    Some(&sign("another secret", NOW, SIGNED_BULK_READ.as_bytes())),
                ),
            ),
            (
                "stale",
                bulk_read(
                    NOW - 600,
                    Some(&sign(SECRET, NOW - 600, SIGNED_BULK_READ.as_bytes())),
                ),
            ),
            (
                "signed as a read of one asset",
                bulk_read(
                    NOW,
                    Some(&sign(SECRET, NOW, signed_read("host-7").as_bytes())),
                ),
            ),
            (
                "signed over GET /assets/",
                bulk_read(NOW, Some(&sign(SECRET, NOW, signed_read("").as_bytes()))),
            ),
            (
                "no timestamp",
                Request::get("/assets")
                    .header(HEADER_SIGNATURE, signed.as_str())
                    .body(Body::empty())
                    .unwrap(),
            ),
        ] {
            assert_eq!(
                answered(&app, request).await.0,
                StatusCode::UNAUTHORIZED,
                "{why}"
            );
        }
        assert_eq!(
            *reached.lock().unwrap(),
            1,
            "none of these reached the handler"
        );

        let failing = asset_states_app(Arc::default(), || Err("Watchtower is down".into()));
        assert_eq!(
            answered(&failing, bulk_read(NOW, Some(&signed))).await.0,
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    /// What the core would refuse as a whole is not answered but 500: more than 10,000 assets or
    /// 4 MiB, an asset twice, or a summary that breaks the rules of a label of live details with
    /// at most 200 characters (language tags of 2 to 8 lowercase letters, each text trimmed, at
    /// least one not empty). An answer at the limits is answered.
    #[tokio::test]
    async fn a_bulk_read_that_breaks_the_contract_is_answered_500() {
        use crate::live_details::{DetailState, Label};
        let entry = |reference: String, summary: Option<Label>| Entry {
            reference,
            state: DetailState::Ok,
            summary,
            remote_access: None,
        };
        let one = |summary: &[(&str, &str)]| {
            let summary = summary
                .iter()
                .map(|(language, text)| ((*language).to_owned(), (*text).to_owned()))
                .collect();
            vec![entry("host-1".into(), Some(summary))]
        };
        let many = |n: usize, summary: &[(&str, &str)]| -> Vec<Entry> {
            (0..n)
                .map(|i| Entry {
                    reference: format!("host-{i}"),
                    ..one(summary).remove(0)
                })
                .collect()
        };
        let at_most = "à".repeat(200);
        let longest = format!("  {at_most} ");
        let too_long = "à".repeat(201);
        let heavy = "x".repeat(200);
        let status = |entries: Vec<Entry>| async move {
            let app = asset_states_app(Arc::default(), move || Ok(entries.clone()));
            let signed = sign(SECRET, NOW, SIGNED_BULK_READ.as_bytes());
            answered(&app, bulk_read(NOW, Some(&signed))).await.0
        };

        for (why, entries) in [
            ("10,000 assets", many(10_000, &[("en", "ok")])),
            ("200 characters", one(&[("en", &at_most), ("it", &at_most)])),
            ("200 characters once trimmed", one(&[("en", &longest)])),
            (
                "an empty language beside another",
                one(&[("en", "online"), ("it", " ")]),
            ),
            ("a tag of 8 letters", one(&[("abcdefgh", "online")])),
            ("no summary", vec![entry("host-1".into(), None)]),
        ] {
            assert_eq!(status(entries).await, StatusCode::OK, "{why}");
        }
        for (why, entries) in [
            ("10,001 assets", many(10_001, &[("en", "ok")])),
            (
                "more than 4 MiB",
                many(10_000, &[("de", &heavy), ("en", &heavy), ("it", &heavy)]),
            ),
            (
                "an asset twice",
                vec![entry("host-1".into(), None), entry("host-1".into(), None)],
            ),
            (
                "201 characters",
                one(&[("en", "online"), ("it", &too_long)]),
            ),
            ("an empty summary", one(&[])),
            ("only blank texts", one(&[("en", "  "), ("it", "")])),
            ("an upper-case tag", one(&[("EN", "online")])),
            ("a tag of one letter", one(&[("e", "online")])),
            ("a tag of 9 letters", one(&[("abcdefghi", "online")])),
            ("a tag with a region", one(&[("en-gb", "online")])),
        ] {
            assert_eq!(
                status(entries).await,
                StatusCode::INTERNAL_SERVER_ERROR,
                "{why}"
            );
        }
    }

    /// An add-on that does not offer the bulk read, serving its live details alone or with remote
    /// access, answers the core's signed bulk read 404, which the core takes as not offering it.
    #[tokio::test]
    async fn an_addon_without_the_bulk_read_answers_404() {
        use crate::live_details::{DetailState, LiveDetails};
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let live_details = live_details_router(verifier, |_reference: String| async move {
            Ok(Some(LiveDetails {
                state: DetailState::Ok,
                fields: vec![],
                links: vec![],
            }))
        });
        let signed = sign(SECRET, NOW, SIGNED_BULK_READ.as_bytes());
        for (router, app) in [
            ("live details", live_details),
            ("remote access", remote_access_app(Arc::default())),
        ] {
            assert_eq!(
                answered(&app, bulk_read(NOW, Some(&signed))).await.0,
                StatusCode::NOT_FOUND,
                "{router}"
            );
        }
    }

    /// An add-on that offers remote access and the bulk read merges both routers: each of the
    /// core's three requests reaches its own handler, the bulk read beside the read of one asset
    /// and the request for a link on the same `/assets` paths.
    #[tokio::test]
    async fn the_routers_of_remote_access_and_asset_states_merge() {
        use crate::live_details::DetailState;
        use serde_json::json;
        let asked: Arc<Mutex<Vec<(String, LinkRequest)>>> = Arc::default();
        let app = remote_access_app(asked.clone()).merge(asset_states_app(Arc::default(), || {
            Ok(vec![Entry {
                reference: "node//pc 42".into(),
                state: DetailState::Ok,
                summary: None,
                remote_access: None,
            }])
        }));

        assert_eq!(
            answered(
                &app,
                bulk_read(NOW, Some(&sign(SECRET, NOW, SIGNED_BULK_READ.as_bytes())))
            )
            .await,
            (
                StatusCode::OK,
                json!({"assets": [{"reference": "node//pc 42", "state": "ok"}]})
            )
        );
        assert_eq!(
            answered(
                &app,
                read(
                    "node%2F%2Fpc%2042",
                    NOW,
                    &sign(SECRET, NOW, signed_read("node//pc 42").as_bytes())
                )
            )
            .await,
            (
                StatusCode::OK,
                json!({"state": "ok", "fields": [], "links": [],
                       "remote_access": {"views": ["desktop", "terminal"], "online": true}})
            )
        );
        let desktop = r#"{"view":"desktop","agent_name":"Marco Bellini"}"#;
        assert_eq!(
            answered(
                &app,
                link_request(
                    "node%2F%2Fpc%2042",
                    NOW,
                    &signed_link("node//pc 42", desktop),
                    desktop
                )
            )
            .await
            .0,
            StatusCode::OK
        );
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    /// An add-on that does not offer remote access answers the core's reads byte for byte as
    /// before remote access came, with no `remote_access` at all, and has no endpoint for the
    /// core's requests for a link, which the core then takes as the add-on's failure.
    #[tokio::test]
    async fn an_addon_without_remote_access_answers_as_before() {
        use crate::live_details::{DetailState, Field, LiveDetails, in_english};
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let app = live_details_router(verifier, |_reference: String| async move {
            Ok(Some(LiveDetails {
                state: DetailState::Warning,
                fields: vec![Field::new(in_english("Disk /var"), "91% full")],
                links: vec![],
            }))
        });

        let response = app
            .clone()
            .oneshot(read(
                "host-7",
                NOW,
                &sign(SECRET, NOW, signed_read("host-7").as_bytes()),
            ))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(
            std::str::from_utf8(&body).unwrap(),
            r#"{"state":"warning","fields":[{"label":{"en":"Disk /var"},"value":"91% full"}],"links":[]}"#
        );

        let request = r#"{"view":"desktop","agent_name":"Marco Bellini"}"#;
        let asked = app
            .oneshot(link_request(
                "host-7",
                NOW,
                &signed_link("host-7", request),
                request,
            ))
            .await
            .unwrap();
        assert_eq!(asked.status(), StatusCode::NOT_FOUND);
    }

    /// The typed routers answer the typed values the handler gives, the one of remote access with
    /// the remote access offered beside them and the core's requests for a link.
    #[tokio::test]
    async fn the_typed_routers_answer_problems_measures_and_times() {
        use crate::live_details::{
            DetailState, Measure, Problem, ProblemState, StandardMeasure, Time, TypedDetails, Unit,
            in_english,
        };
        use crate::remote_access::{RemoteAccess, View};
        use serde_json::json;
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let started = time::OffsetDateTime::from_unix_timestamp(NOW as i64 - 86_400).unwrap();
        let details = move || {
            TypedDetails::new(DetailState::Warning)
                .problem(Problem::new(
                    "Less than 10% free on C:",
                    ProblemState::Warning,
                ))
                .measure(
                    Measure::new(in_english("Disk C:"), 92.0, Unit::Percent)
                        .standard_measure(StandardMeasure::volume("c:\\")),
                )
                .time(
                    Time::new(in_english("Started"), started)
                        .standard_measure(StandardMeasure::boot()),
                )
        };
        let typed = json!({
            "state": "warning",
            "problems": [{"name": "Less than 10% free on C:", "state": "warning"}],
            "measures": [{"label": {"en": "Disk C:"}, "value": 92, "unit": "percent",
                          "measure": "volume:C:"}],
            "times": [{"label": {"en": "Started"}, "at": "2026-11-17T11:06:40Z",
                       "measure": "boot"}],
            "fields": [],
            "links": []
        });
        let signed = |reference: &str| sign(SECRET, NOW, signed_read(reference).as_bytes());

        let app = typed_live_details_router(verifier.clone(), move |reference: String| {
            let details = details();
            async move { Ok((reference == "host-7").then_some(details)) }
        });
        assert_eq!(
            answered(&app, read("host-7", NOW, &signed("host-7"))).await,
            (StatusCode::OK, typed.clone())
        );
        assert_eq!(
            answered(&app, read("host-8", NOW, &signed("host-8")))
                .await
                .0,
            StatusCode::NOT_FOUND
        );

        let app = typed_remote_access_router(
            verifier,
            move |_reference: String| {
                let details = details().remote_access(RemoteAccess {
                    views: vec![View::Desktop],
                    online: true,
                });
                async move { Ok(Some(details)) }
            },
            |_reference: String, _request: LinkRequest| async {
                Ok(LinkAnswer::Refused(crate::remote_access::Refusal::Offline))
            },
        );
        let mut offered = typed;
        offered["remote_access"] = json!({"views": ["desktop"], "online": true});
        assert_eq!(
            answered(&app, read("pc-42", NOW, &signed("pc-42"))).await,
            (StatusCode::OK, offered)
        );
        let request = r#"{"view":"desktop","agent_name":"Marco Bellini"}"#;
        assert_eq!(
            answered(
                &app,
                link_request("pc-9", NOW, &signed_link("pc-9", request), request)
            )
            .await,
            (StatusCode::CONFLICT, json!({"refused": "offline"}))
        );
    }

    /// What the core would refuse as a whole is not answered but 500, from every router of live
    /// details: typed values over a limit, and live details or an offering of remote access over
    /// one too, which the core would show as unavailable all the same.
    #[tokio::test]
    async fn live_details_that_break_the_contract_are_answered_500() {
        use crate::live_details::{DetailState, Field, LiveDetails, Measure, TypedDetails, Unit};
        use crate::live_details::{Label, in_english};
        use crate::remote_access::Offering;
        let verifier = Verifier::new(SECRET).with_clock(|| UNIX_EPOCH + Duration::from_secs(NOW));
        let signed = sign(SECRET, NOW, signed_read("host-7").as_bytes());
        let fields = |n: usize| vec![Field::new(in_english("Disk"), "57%"); n];

        let typed = |details: TypedDetails| {
            typed_live_details_router(verifier.clone(), move |_reference: String| {
                let details = details.clone();
                async move { Ok(Some(details)) }
            })
        };
        let bar_of_nothing = TypedDetails::new(DetailState::Ok)
            .measure(Measure::new(in_english("Disk"), 0.0, Unit::Bytes).max(0.0));
        let unlabelled =
            TypedDetails::new(DetailState::Ok).measure(Measure::new(Label::new(), 1.0, Unit::Rpm));
        for (why, app) in [
            ("a maximum of 0", typed(bar_of_nothing)),
            ("a measure without a label", typed(unlabelled)),
            (
                "41 fields",
                live_details_router(verifier.clone(), move |_reference: String| async move {
                    Ok(Some(LiveDetails {
                        state: DetailState::Ok,
                        fields: fields(41),
                        links: vec![],
                    }))
                }),
            ),
            (
                "an offering with 41 fields",
                remote_access_router(
                    verifier.clone(),
                    move |_reference: String| async move {
                        Ok(Some(Offering {
                            details: LiveDetails {
                                state: DetailState::Ok,
                                fields: fields(41),
                                links: vec![],
                            },
                            remote_access: None,
                        }))
                    },
                    |_reference: String, _request: LinkRequest| async {
                        Ok(LinkAnswer::Refused(crate::remote_access::Refusal::Offline))
                    },
                ),
            ),
        ] {
            assert_eq!(
                answered(&app, read("host-7", NOW, &signed)).await,
                (StatusCode::INTERNAL_SERVER_ERROR, serde_json::Value::Null),
                "{why}"
            );
        }
    }
}
