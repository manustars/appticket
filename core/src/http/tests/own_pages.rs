//! A change with a session is taken only from the installation's own pages (docs/deploy.md,
//! "Requests from other sites"). The routes are those of the specification, so that a new one is
//! walked here without a test of its own.

use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;

use super::{Client, Logs, addon, agent_with, sample};
use crate::customer_access::CustomerAccess;
use crate::http::{AppState, OwnOrigin};
use crate::testing;

const ADDRESS: &str = "https://helpdesk.example.com";

/// The headers `given`, in their order; one may be repeated.
fn headers(given: &[(&'static str, &[u8])]) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, value) in given {
        headers.append(
            HeaderName::from_static(name),
            HeaderValue::from_bytes(value).unwrap(),
        );
    }
    headers
}

fn from_another_site() -> HeaderMap {
    headers(&[
        ("sec-fetch-site", b"cross-site"),
        ("origin", b"https://elsewhere.test"),
    ])
}

/// The refusal, as the UI recognises it.
fn refusal() -> (StatusCode, Value) {
    (
        StatusCode::FORBIDDEN,
        json!({
            "error": "Nothing was changed, as the browser says that the request does not come \
                      from the help desk's own pages: open the help desk at its usual address and \
                      try again.",
            "code": "not_from_own_pages",
        }),
    )
}

fn is_refusal(answer: &(StatusCode, Value)) -> bool {
    answer.1["code"] == "not_from_own_pages"
}

/// An operation of the specification, on what the help desk of [`Desk`] holds.
struct Operation {
    method: String,
    path: String,
    uri: String,
    body: Option<Value>,
}

impl Operation {
    fn is_for_the_portal(&self) -> bool {
        self.path.starts_with("/api/portal/")
    }
}

/// An Administrator and a requester, and what the routes are asked about.
struct Desk {
    agent: Client,
    requester: Client,
    /// What `{number}`, `{name}` and `{id}` stand for, the last by how the path starts.
    ticket: i64,
    addon: &'static str,
    ids: Vec<(&'static str, Uuid)>,
}

impl Desk {
    async fn new(db: &PgPool) -> Desk {
        let agent = Client::new(db).await;
        // Another agent, as changing an agent's password or access can end their session.
        let lena = agent_with(db, "lena@northgate.test", &[], &CustomerAccess::All).await;
        let brightfield = testing::customer(db, "Brightfield").await;
        let ada = testing::requester(db, brightfield, "ada@brightfield.test").await;
        let laptop = testing::asset_kind(db, "Laptop").await;
        let details = testing::asset_details(laptop, "Laptop 7", None, None, Some(ada));
        let asset = crate::catalog::create_asset(db, brightfield, &details)
            .await
            .unwrap();
        let service = crate::catalog::create_service(db, "Hosted mail", "")
            .await
            .unwrap();
        crate::addons::register(db, "watchtower", "http://127.0.0.1:9", &[], &[])
            .await
            .unwrap();
        Desk {
            ticket: testing::ticket(db, brightfield, Some(ada), "<a@brightfield.test>").await,
            requester: Client::requester(db, "ada@brightfield.test").await,
            addon: "watchtower",
            ids: vec![
                ("/api/admin/agents/", lena.agent),
                ("/api/customers/", brightfield),
                ("/api/requesters/", ada),
                ("/api/asset-kinds/", laptop),
                ("/api/assets/", asset),
                ("/api/services/", service),
            ],
            agent,
        }
    }

    /// Every operation of the specification whose method `wanted` says.
    fn operations(&self, wanted: impl Fn(&str) -> bool) -> Vec<Operation> {
        let spec = serde_json::to_value(crate::http::openapi()).unwrap();
        let mut operations = Vec::new();
        for (path, methods) in spec["paths"].as_object().unwrap() {
            let id = self
                .ids
                .iter()
                .find(|(start, _)| path.starts_with(start))
                .map_or(Uuid::nil(), |(_, id)| *id);
            for (method, operation) in methods.as_object().unwrap() {
                if !wanted(method) {
                    continue;
                }
                operations.push(Operation {
                    method: method.to_uppercase(),
                    path: path.clone(),
                    uri: path
                        .replace("{number}", &self.ticket.to_string())
                        .replace("{name}", self.addon)
                        .replace("{id}", &id.to_string()),
                    body: operation
                        .pointer("/requestBody/content/application~1json/schema")
                        .map(|schema| sample(&spec, schema)),
                });
            }
        }
        operations
    }

    fn reads(&self) -> Vec<Operation> {
        self.operations(|method| method == "get")
    }

    fn changes(&self) -> Vec<Operation> {
        let changes = self.operations(|method| !matches!(method, "get" | "head" | "options"));
        // Some of each side's, with and without a body, and the add-ons'.
        for known in [
            "POST /api/tickets",
            "DELETE /api/session",
            "POST /api/portal/tickets",
            "DELETE /api/portal/session",
            "POST /api/addon/tickets",
        ] {
            assert!(
                changes
                    .iter()
                    .any(|change| format!("{} {}", change.method, change.path) == known),
                "{known} is not in the specification"
            );
        }
        changes
    }

    /// Everything the API gives the agent and the requester.
    async fn all_that_is_read(&self) -> Vec<(String, StatusCode, Value)> {
        let mut all = Vec::new();
        for read in self.reads() {
            let client = if read.is_for_the_portal() {
                &self.requester
            } else {
                &self.agent
            };
            let (status, body) = client.call("GET", &read.uri, None).await;
            all.push((read.uri, status, body));
        }
        all
    }
}

async fn send(client: &Client, operation: &Operation, headers: &HeaderMap) -> (StatusCode, Value) {
    let body = operation.body.clone();
    let (status, _, json) = client
        .send(&operation.method, &operation.uri, body, headers)
        .await;
    (status, json)
}

#[sqlx::test]
async fn a_change_another_site_starts_with_a_session_is_refused_on_every_route(db: PgPool) {
    let desk = Desk::new(&db).await;
    let before = desk.all_that_is_read().await;
    for client in [&desk.agent, &desk.requester] {
        for change in desk.changes() {
            let answer = send(client, &change, &from_another_site()).await;
            assert_eq!(answer, refusal(), "{} {}", change.method, change.uri);
        }
    }
    // Both are still signed in, as the reads say.
    assert_eq!(desk.all_that_is_read().await, before);
}

/// The refusal needs neither the database nor a body: nothing is read before it.
#[sqlx::test]
async fn nothing_is_read_before_the_refusal(db: PgPool) {
    let desk = Desk::new(&db).await;
    let mut changes = desk.changes();
    // A route that changes nothing and is not in the specification is no exception.
    changes.push(Operation {
        method: "POST".to_owned(),
        path: "/api/openapi.json".to_owned(),
        uri: "/api/openapi.json".to_owned(),
        body: None,
    });
    db.close().await;
    for mut change in changes {
        change.body = None;
        let answer = send(&desk.agent, &change, &from_another_site()).await;
        assert_eq!(answer, refusal(), "{} {}", change.method, change.uri);
    }
}

#[sqlx::test]
async fn a_change_from_the_own_pages_or_without_the_headers_reaches_every_route(db: PgPool) {
    let desk = Desk::new(&db).await;
    let mut changes = desk.changes();
    // The requester's first, as an agent's may end their customer; signing out last.
    changes.sort_by_key(|change| {
        let signs_out = change.method == "DELETE" && change.path.ends_with("/session");
        (signs_out, !change.is_for_the_portal())
    });
    for change in changes {
        for given in [
            headers(&[
                ("sec-fetch-site", b"same-origin"),
                ("origin", ADDRESS.as_bytes()),
            ]),
            HeaderMap::new(),
        ] {
            let client = if change.is_for_the_portal() {
                &desk.requester
            } else {
                &desk.agent
            };
            let what = format!("{} {} with {given:?}", change.method, change.uri);
            let answer = send(client, &change, &given).await;
            assert!(!is_refusal(&answer), "{what}");
            // The session opens the route, but for the add-ons', and signing in, which asks for
            // more than one.
            let asks_for_more = change.path.starts_with("/api/addon/")
                || (change.method == "POST" && change.path.ends_with("/session"));
            assert!(
                asks_for_more || answer.0 != StatusCode::UNAUTHORIZED,
                "{what}: {answer:?}"
            );
        }
    }
}

/// Reads are not checked, nor the returns from an identity provider, which are reads too.
#[sqlx::test]
async fn a_read_another_site_starts_is_answered_as_any_other(db: PgPool) {
    let desk = Desk::new(&db).await;
    for read in desk.reads() {
        for client in [&desk.agent, &desk.requester] {
            let own = send(client, &read, &HeaderMap::new()).await;
            let answer = send(client, &read, &from_another_site()).await;
            assert_eq!(answer, own, "{}", read.uri);
        }
    }
}

#[sqlx::test]
async fn a_refused_change_does_nothing_and_the_same_one_from_the_own_pages_does_it(db: PgPool) {
    let desk = Desk::new(&db).await;
    let own = headers(&[("sec-fetch-site", b"same-origin")]);
    let ticket = format!("/api/tickets/{}", desk.ticket);
    let portal_ticket = format!("/api/portal/tickets/{}", desk.ticket);
    let written = |ticket: Value| ticket.to_string().matches("Any news?").count();

    let note = Some(json!({"body": "Any news?"}));
    let messages = format!("{portal_ticket}/messages");
    let notes = format!("{ticket}/notes");
    for (client, uri, seen_at) in [
        (&desk.agent, &notes, &ticket),
        (&desk.requester, &messages, &portal_ticket),
    ] {
        let (status, _, refused) = client
            .send("POST", uri, note.clone(), &from_another_site())
            .await;
        assert_eq!((status, refused), refusal(), "{uri}");
        assert_eq!(written(client.get(seen_at).await), 0, "{uri}");
        let (status, _, body) = client.send("POST", uri, note.clone(), &own).await;
        assert!(status.is_success(), "{uri}: {body}");
        assert_eq!(written(client.get(seen_at).await), 1, "{uri}");
    }

    for (client, session) in [
        (&desk.agent, "/api/session"),
        (&desk.requester, "/api/portal/session"),
    ] {
        let (status, _, refused) = client
            .send("DELETE", session, None, &from_another_site())
            .await;
        assert_eq!((status, refused), refusal(), "{session}");
        client.get(session).await;
        let (status, _, _) = client.send("DELETE", session, None, &own).await;
        assert_eq!(status, StatusCode::OK, "{session}");
        let (status, _) = client.call("GET", session, None).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{session}");
    }
}

/// Another site's requests do not keep an agent signed in who has left.
#[sqlx::test]
async fn a_refused_change_is_no_activity(db: PgPool) {
    let agent = Client::new(&db).await;
    let time = agent.state.session_limits.clock();
    let minutes = |n: u64| std::time::Duration::from_secs(n * 60);
    agent.get("/api/session").await;
    time.advance(minutes(40));
    let (status, _, refused) = agent
        .send("DELETE", "/api/session", None, &from_another_site())
        .await;
    assert_eq!((status, refused), refusal());
    time.advance(minutes(40));
    let (status, _) = agent.call("GET", "/api/session", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn an_add_on_s_calls_pass_whatever_the_headers_say(db: PgPool) {
    let desk = Desk::new(&db).await;
    let bot = addon(&db, &desk.agent, "assistant", &["tickets:read"]).await;
    for change in desk.changes() {
        if change.path.starts_with("/api/addon/") {
            let answer = send(&bot, &change, &from_another_site()).await;
            assert!(!is_refusal(&answer), "{} {}", change.method, change.uri);
            assert_ne!(answer.0, StatusCode::UNAUTHORIZED, "{}", change.uri);
        }
    }
    let name = Some(json!({"display_name": "Night Assistant"}));
    let (status, _, body) = bot
        .send("PUT", "/api/addon/display-name", name, &from_another_site())
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let addons = desk.agent.get("/api/admin/addons").await;
    assert!(addons.to_string().contains("Night Assistant"), "{addons}");
}

/// Signs out with `given` headers from an installation at `address`: whether the core took it.
async fn is_taken(db: &PgPool, address: Option<&str>, given: &[(&'static str, &[u8])]) -> bool {
    let state = AppState {
        own_origin: OwnOrigin::of(address),
        ..AppState::for_tests(db)
    };
    let browser = Client::with_cookie(state, "hd_session=nobody-has-this");
    let (status, _, body) = browser
        .send("DELETE", "/api/session", None, &headers(given))
        .await;
    let refused = (status, body) == refusal();
    assert!(refused || status == StatusCode::OK, "{given:?}: {status}");
    !refused
}

/// `Sec-Fetch-Site` decides alone where the browser sends it, whatever the address, the host the
/// proxy names and `Origin`.
#[sqlx::test]
async fn sec_fetch_site_decides_where_there_is_one(db: PgPool) {
    for address in [Some(ADDRESS), None] {
        for (site, taken) in [
            ("same-origin", true),
            // The person's own doing, such as sending again what the browser kept.
            ("none", true),
            ("same-site", false),
            ("cross-site", false),
            ("", false),
            ("same-origin, same-origin", false),
            ("anything else", false),
        ] {
            for origin in [ADDRESS, "https://elsewhere.test"] {
                let given: &[(&'static str, &[u8])] = &[
                    ("host", b"core:8080"),
                    ("sec-fetch-site", site.as_bytes()),
                    ("origin", origin.as_bytes()),
                ];
                assert_eq!(is_taken(&db, address, given).await, taken, "{site:?}");
            }
        }
        let twice: &[(&'static str, &[u8])] = &[
            ("sec-fetch-site", b"same-origin"),
            ("sec-fetch-site", b"same-origin"),
        ];
        assert!(!is_taken(&db, address, twice).await, "repeated");
        let unreadable: &[(&'static str, &[u8])] = &[("sec-fetch-site", b"\xff")];
        assert!(!is_taken(&db, address, unreadable).await, "unreadable");
    }
}

/// Without `Sec-Fetch-Site`, `Origin` is compared with the origin of HD_PUBLIC_URL, whatever the
/// host the proxy names.
#[sqlx::test]
async fn origin_is_compared_with_the_installation_s_address(db: PgPool) {
    for (address, origin, taken) in [
        (ADDRESS, ADDRESS, true),
        ("https://helpdesk.example.com/", ADDRESS, true),
        ("  https://HelpDesk.Example.com:443/desk/  ", ADDRESS, true),
        (ADDRESS, "https://helpdesk.example.com:443", true),
        ("https://helpdesk.example.com:8443", ADDRESS, false),
        (
            "https://helpdesk.example.com:8443",
            "https://helpdesk.example.com:8443",
            true,
        ),
        ("http://localhost:5173", "http://localhost:5173", true),
        (
            "https://assistenzà.example.com",
            "https://xn--assistenz-y1a.example.com",
            true,
        ),
        (ADDRESS, "http://helpdesk.example.com", false),
        (ADDRESS, "https://example.com", false),
        (
            ADDRESS,
            "https://helpdesk.example.com.elsewhere.test",
            false,
        ),
        (ADDRESS, "https://elsewhere.test", false),
        (ADDRESS, "null", false),
        (ADDRESS, "", false),
        // The host the request was sent to does not count.
        (ADDRESS, "http://core:8080", false),
    ] {
        let given: &[(&'static str, &[u8])] =
            &[("host", b"core:8080"), ("origin", origin.as_bytes())];
        assert_eq!(
            is_taken(&db, Some(address), given).await,
            taken,
            "{address:?} and {origin:?}"
        );
    }
    let twice: &[(&'static str, &[u8])] = &[
        ("origin", ADDRESS.as_bytes()),
        ("origin", ADDRESS.as_bytes()),
    ];
    assert!(!is_taken(&db, Some(ADDRESS), twice).await, "repeated");
    let unreadable: &[(&'static str, &[u8])] = &[("origin", b"https://helpdesk\xff.example.com")];
    assert!(!is_taken(&db, Some(ADDRESS), unreadable).await);
}

/// An installation that does not say its address, or gives one that is none, is known by the host
/// a request is sent to.
#[sqlx::test]
async fn without_an_address_origin_is_compared_with_the_host(db: PgPool) {
    for address in [
        None,
        Some("  "),
        Some("helpdesk.example.com"),
        Some("helpdesk.example.com:443"),
        Some("mailto:helpdesk@example.com"),
    ] {
        for (host, origin, taken) in [
            ("helpdesk.example.com", ADDRESS, true),
            ("HelpDesk.example.com:443", ADDRESS, true),
            ("helpdesk.example.com", "http://helpdesk.example.com", true),
            (
                "helpdesk.example.com:8443",
                "https://helpdesk.example.com:8443",
                true,
            ),
            ("[::1]:8080", "http://[::1]:8080", true),
            ("helpdesk.example.com:8443", ADDRESS, false),
            ("helpdesk.example.com", "https://elsewhere.test", false),
            ("helpdesk.example.com", "null", false),
            ("not a host", ADDRESS, false),
            ("", ADDRESS, false),
        ] {
            let given: &[(&'static str, &[u8])] =
                &[("host", host.as_bytes()), ("origin", origin.as_bytes())];
            assert_eq!(
                is_taken(&db, address, given).await,
                taken,
                "{address:?}: {host:?} and {origin:?}"
            );
        }
        let no_host: &[(&'static str, &[u8])] = &[("origin", ADDRESS.as_bytes())];
        assert!(!is_taken(&db, address, no_host).await, "{address:?}");
        assert!(is_taken(&db, address, &[]).await, "{address:?}");
    }
}

#[test]
fn an_address_that_is_none_is_said_in_the_log_without_repeating_it() {
    let logs = Logs::default();
    let _capture = logs.capture();
    OwnOrigin::of(Some(ADDRESS));
    OwnOrigin::of(Some(""));
    OwnOrigin::of(None);
    assert_eq!(logs.text(), "");
    OwnOrigin::of(Some("helpdesk.example.com"));
    let said = logs.text();
    assert!(
        said.contains("WARN") && said.contains("HD_PUBLIC_URL is not an https:// or http://"),
        "{said}"
    );
}
