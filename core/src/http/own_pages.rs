//! A request that comes with a session and changes something is taken only from the installation's
//! own pages (docs/deploy.md, "Requests from other sites"). It is checked in front of every
//! route, by the method and the headers alone, so that no route can leave it out. The session
//! cookies are `SameSite=Lax`, with which the browser keeps them from other sites' requests; this
//! is the core's own check of the same.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_extra::extract::cookie::CookieJar;
use url::Url;

use super::ApiError;

const SEC_FETCH_SITE: HeaderName = HeaderName::from_static("sec-fetch-site");

/// The origin of the address the installation is opened at (HD_PUBLIC_URL), which a browser that
/// sends no `Sec-Fetch-Site` names in `Origin` from the installation's own pages. Without one,
/// the host a request was sent to stands for it.
#[derive(Clone, Debug, Default)]
pub struct OwnOrigin(Option<url::Origin>);

impl OwnOrigin {
    /// The origin of `public_url`, if it is given and has one. An address without one does not
    /// stop the core, which without an identity provider never needed it: the log says so.
    pub fn of(public_url: Option<&str>) -> OwnOrigin {
        let Some(given) = public_url.map(str::trim).filter(|url| !url.is_empty()) else {
            return OwnOrigin(None);
        };
        let origin = Url::parse(given)
            .ok()
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .map(|url| url.origin());
        if origin.is_none() {
            tracing::warn!(
                "HD_PUBLIC_URL is not an https:// or http:// address, such as \
                 https://helpdesk.example.com: whether a request comes from the help desk's own \
                 pages is told by the host it was sent to where the browser names only the \
                 address of the page"
            );
        }
        OwnOrigin(origin)
    }

    /// Whether `origin`, as a browser names a page's, is the installation's.
    fn is(&self, origin: &HeaderValue, headers: &HeaderMap) -> bool {
        // `null`, a page that hides where it comes from, is no address and so another site.
        let Some(page) = origin.to_str().ok().and_then(|text| Url::parse(text).ok()) else {
            return false;
        };
        match &self.0 {
            Some(own) => page.origin() == *own,
            // The core speaks plain HTTP behind whatever ends TLS: the scheme is the page's, which
            // also says which port the host leaves out.
            None => only(headers, &header::HOST)
                .and_then(|host| host.to_str().ok())
                .and_then(|host| Url::parse(&format!("{}://{host}", page.scheme())).ok())
                .is_some_and(|asked| asked.origin() == page.origin()),
        }
    }

    /// Whether the browser says that a request with `headers` was started by another site, or says
    /// it in a way the core cannot read. `Sec-Fetch-Site` decides alone where there is one: `none`
    /// is the person's own doing, and another host of the same domain is another site. A request
    /// with neither header, as command-line clients send, says nothing.
    fn says_another_site(&self, headers: &HeaderMap) -> bool {
        if headers.contains_key(SEC_FETCH_SITE) {
            return !only(headers, &SEC_FETCH_SITE)
                .is_some_and(|site| site == "same-origin" || site == "none");
        }
        headers.contains_key(header::ORIGIN)
            && !only(headers, &header::ORIGIN).is_some_and(|origin| self.is(origin, headers))
    }
}

/// The value of the header `name`; `None` when it is missing, or repeated, which no browser does.
fn only<'a>(headers: &'a HeaderMap, name: &HeaderName) -> Option<&'a HeaderValue> {
    let mut values = headers.get_all(name).iter();
    values.next().filter(|_| values.next().is_none())
}

/// Refuses a request that comes with an agent's or a requester's session, changes something and
/// was started by another site, before anything of it is read. The session need not be live: that
/// takes the database to know.
pub(super) async fn required(
    State(own_origin): State<OwnOrigin>,
    request: Request,
    next: Next,
) -> Response {
    let reads = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    let headers = request.headers();
    if reads || !own_origin.says_another_site(headers) || !has_session(headers) {
        return next.run(request).await;
    }
    tracing::warn!(
        method = %request.method(),
        path = request.uri().path(),
        sec_fetch_site = ?headers.get(SEC_FETCH_SITE),
        origin = ?headers.get(header::ORIGIN),
        "refused a change that did not start from the help desk's own pages; if it did, check \
         HD_PUBLIC_URL"
    );
    ApiError::NotFromOwnPages.into_response()
}

fn has_session(headers: &HeaderMap) -> bool {
    let jar = CookieJar::from_headers(headers);
    [crate::auth::SESSION_COOKIE, crate::portal::SESSION_COOKIE]
        .iter()
        .any(|name| jar.get(name).is_some())
}
