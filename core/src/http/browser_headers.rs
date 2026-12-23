//! The headers that tell a browser what it may do with an answer, on every answer of the core:
//! pages, the API, files, errors and redirects (docs/deploy.md, "Headers for the
//! browser"). Strict-Transport-Security is not among them: it belongs to whatever ends TLS in
//! front of the core.

use std::sync::Arc;

use axum::Router;
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::Response;

/// What a page of the UI or the portal may load: its own installation's scripts, styles, fonts
/// and images, and nothing else; it talks to the same installation. No form is ever sent by the
/// browser itself: the scripts send them. `frame-ancestors`, added to it, says who may show the
/// page in a frame.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     font-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'";

/// Everything that is not a page, when a browser opens it by itself: nothing runs, loads, is sent
/// or is shown in a frame. The directives after the first are those it does not stand for.
const NOTHING_RUNS: &str = "default-src 'none'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'; sandbox";

/// Marks an answer of the service that gives the pages (web.rs), whatever its status: the headers
/// of a 304 replace those the browser kept with the page.
#[derive(Clone, Copy)]
pub(super) struct Page;

/// The other web sites allowed to show the help desk in a frame, as origins. Empty: none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameAncestors(Arc<[String]>);

/// Origins separated by commas; empty entries are left out, so an empty text allows no site.
pub fn parse_frame_ancestors(text: &str) -> Result<FrameAncestors, String> {
    text.split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            origin(entry).ok_or_else(|| {
                format!(
                    "HD_FRAME_ANCESTORS must be a list of origins separated by commas, each \
                     https:// or http:// with a host name and, if needed, a port, such as \
                     https://intranet.example.com, and {entry:?} is not one"
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|origins| FrameAncestors(origins.into()))
}

/// `text` as an origin a policy can name: a scheme, a host in ASCII letters (or an IPv4 address,
/// as a policy has no way to write an IPv6 one) and maybe a port, with nothing around them. The
/// origin goes into a header, so only these characters are let through.
fn origin(text: &str) -> Option<String> {
    let text = text.to_ascii_lowercase();
    let (scheme, authority) = text.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let (host, port) = match authority.split_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let label = |label: &str| {
        !label.is_empty()
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let port_is_one = |port: &str| {
        port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse().is_ok_and(|p: u16| p > 0)
    };
    (host.split('.').all(label) && port.is_none_or(port_is_one)).then_some(text)
}

/// `app` with the headers on every answer, those of its fallbacks included; pages may be shown in
/// a frame by the sites of `frame_ancestors`.
pub(super) fn on_every_answer(app: Router, frame_ancestors: &FrameAncestors) -> Router {
    let no_site = frame_ancestors.0.is_empty();
    let allowed = if no_site {
        "'none'".to_owned()
    } else {
        frame_ancestors.0.join(" ")
    };
    let page_policy = HeaderValue::try_from(format!("{PAGE_POLICY}; frame-ancestors {allowed}"))
        .expect("origins are plain ASCII");
    app.layer(map_response(move |mut response: Response| {
        let page = response.extensions().get::<Page>().is_some();
        let headers = response.headers_mut();
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        );
        // The help desk's own requests keep their referrer; other sites get none.
        headers.insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("same-origin"),
        );
        headers.insert(
            header::CONTENT_SECURITY_POLICY,
            if page {
                page_policy.clone()
            } else {
                HeaderValue::from_static(NOTHING_RUNS)
            },
        );
        // frame-ancestors for what does not know it. It cannot name a site, so it is left out of
        // the pages that some may show.
        if no_site || !page {
            headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
        }
        std::future::ready(response)
    }))
}
