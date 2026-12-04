//! Endpoints for axum (feature `axum`) that check the core's signature before the add-on's
//! handler runs, in three routers:
//!
//! - [`events_router`], `POST /events`, which parses each delivery's envelope;
//! - [`live_details_router`], `GET /assets/{reference}`, which answers the live details of an
//!   asset;
//! - [`remote_access_router`], for an add-on that offers remote access in place of the one before:
//!   the same `GET /assets/{reference}`, with the remote access offered, and `POST
//!   /assets/{reference}/remote-access`, which answers the core's requests for a link.
//!
//! Merge the events router with one of the other two to serve both.
//!
//! The core waits at most 10 seconds for an event's answer and delivers one event at a time, so a
//! handler that has slow work to do should start it in the background and return at once. It
//! waits 2 seconds for live details, so a handler should answer from what it already knows, and 10
//! seconds for a link.

use std::future::Future;

use axum::{
    Json, Router,
    body::Bytes,
    extract::Path,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{MethodRouter, get, post},
};
use serde::{Deserialize, Serialize};

use crate::events::{Envelope, HEADER_SIGNATURE, HEADER_TIMESTAMP};
use crate::live_details::LiveDetails;
use crate::remote_access::{LinkAnswer, LinkRequest, Offering, Refusal, View};
use crate::signature::{Verifier, VerifyError, signed_link_request, signed_read};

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
/// - 503 when the handler failed: agents see the details as unavailable.
pub fn live_details_router<H, F>(verifier: Verifier, handler: H) -> Router
where
    H: Fn(String) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Option<LiveDetails>, HandlerError>> + Send + 'static,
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
/// its signature and timestamp check out, and what it gives is answered as JSON.
fn details_route<H, F, D>(verifier: Verifier, handler: H) -> MethodRouter
where
    H: Fn(String) -> F + Clone + Send + Sync + 'static,
    F: Future<Output = Result<Option<D>, HandlerError>> + Send + 'static,
    D: Serialize,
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
                Ok(Some(details)) => Json(details).into_response(),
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

/// A router with `POST /events`. Each event reaches `handler` only after its signature and
/// timestamp check out, so its body can be trusted. Answers:
///
/// - 204 when the handler took the event;
/// - 401 when the signature or the timestamp is wrong;
/// - 400 when the body is not an envelope;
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
        }),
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
}
