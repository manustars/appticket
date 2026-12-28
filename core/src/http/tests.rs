//! Tests of the HTTP API through the real router, signed in as an agent.

use std::net::SocketAddr;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, HeaderName, Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

use super::{AppState, router};
use crate::asset_kinds::AssetKindIcon;
use crate::customer_access::CustomerAccess;
use crate::testing;

mod addon_catalog;
mod addon_display_names;
mod addon_redirects;
mod addon_state;
mod agreed_dates;
mod asset_kind_icons;
mod asset_list;
mod asset_states;
mod assets_within_access;
mod assignees_within_access;
mod automatic_messages;
mod browser_headers;
mod crossing_changes;
mod customer_access;
mod customer_sla;
mod customers_narrowed;
mod default_role;
mod figures_per_agent;
mod find_requesters;
mod hardware_uuid;
mod inbound_mail_limits;
mod inbox_time_limit;
mod inbox_within_access;
mod installation_wide;
mod link_by_hand;
mod link_proposals_by_hardware_uuid;
mod live_details;
mod moves_within_access;
mod my_open_count;
mod name_lists;
mod own_pages;
mod own_password;
mod parents_within_access;
mod portal_identity_provider;
mod portal_messages;
mod portal_open_ticket;
mod portal_sessions;
mod portal_sessions_end;
mod portal_sign_in;
mod portal_tickets;
mod proposals_within_access;
mod provider_sign_ins_under_way;
mod references_within_access;
mod remote_access;
mod requesters_within_access;
mod services_within_access;
pub mod session_limits;
mod sla_what_if;
mod slas;
mod solution;
mod statistics;
mod statistics_agents;
mod statistics_customers;
mod statistics_deadlines;
mod statistics_export;
mod statistics_overview;
mod statistics_sla;
mod statistics_team;
mod statistics_times;
mod supervisor_role;
mod ticket_actions_within_access;
mod ticket_deadlines;
mod ticket_history;
mod ticket_list_bench_rows;
mod ticket_list_pages;
mod ticket_origin;
mod ticket_references;
mod ticket_topics;
mod ticket_turns;
mod ticket_waiting_reason;
mod tickets_at_risk;
mod tickets_following_closed_ones;
mod tickets_of_an_asset;
mod tickets_opened_on_an_asset;
mod tickets_opened_with_a_priority;
mod tickets_within_access;
mod topic_proposals;
mod topics;
mod unknown_proposals;

/// What the core logs on this thread while the guard [`Logs::capture`] returns is kept.
#[derive(Clone, Default)]
struct Logs(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl Logs {
    fn capture(&self) -> (tracing::Dispatch, tracing::subscriber::DefaultGuard) {
        // With a single dispatcher, tracing asks only the default of the thread that logs from a
        // place first whether that place is heard; another test's thread has none, and would mark
        // a place this test logs from as never heard. A second one, silent and kept as long as
        // the capture, makes tracing ask every dispatcher.
        let silent = tracing::Dispatch::new(
            tracing_subscriber::fmt()
                .with_writer(std::io::sink)
                .finish(),
        );
        let logs = self.clone();
        let guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_writer(move || logs.clone())
                .with_ansi(false)
                .finish(),
        );
        (silent, guard)
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap()).into_owned()
    }
}

impl std::io::Write for Logs {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A client calling with the token of a new add-on called `name` that has `scopes`.
async fn addon(db: &PgPool, api: &Client, name: &str, scopes: &[&str]) -> Client {
    let scopes: Vec<String> = scopes.iter().map(|s| (*s).to_owned()).collect();
    let registered = crate::addons::register(db, name, "http://127.0.0.1:9", &[], &scopes)
        .await
        .unwrap();
    Client::new_with_token(db, &registered.token, api.agent)
}

/// What an agent sends to move a ticket to `state`: to Waiting, for the customer.
fn state_change(state: &str) -> Value {
    match state {
        "waiting" => serde_json::json!({"state": state, "waiting_reason": "customer"}),
        _ => serde_json::json!({ "state": state }),
    }
}

/// The address of Ada, a requester of Brightfield.
pub const ADA: &str = "ada@brightfield.test";

/// A signed-in client of the API.
pub struct Client {
    state: AppState,
    cookie: String,
    bearer: Option<String>,
    pub agent: Uuid,
}

impl Client {
    /// Signed in as an Administrator.
    pub async fn new(db: &PgPool) -> Client {
        let admin: Uuid = sqlx::query_scalar("SELECT id FROM roles WHERE is_administrator")
            .fetch_one(db)
            .await
            .unwrap();
        Client::with_role(db, "marco@northgate.test", admin).await
    }

    /// Signed in as a new agent with `role` and access to all customers.
    pub async fn with_role(db: &PgPool, email: &str, role: Uuid) -> Client {
        Client::with_access(db, email, role, &CustomerAccess::All).await
    }

    /// Signed in as a new agent with `role` and the customer access `access`.
    pub async fn with_access(
        db: &PgPool,
        email: &str,
        role: Uuid,
        access: &CustomerAccess,
    ) -> Client {
        let agent = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agents (id, email, name, password_hash, role_id, all_customers)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(agent)
        .bind(email)
        .bind(email.split('@').next().unwrap())
        .bind(crate::auth::hash_password("pw").unwrap())
        .bind(role)
        .bind(access.is_all())
        .execute(db)
        .await
        .unwrap();
        if let CustomerAccess::Only(customers) = access {
            sqlx::query(
                "INSERT INTO agent_customers (agent_id, customer_id) SELECT $1, unnest($2::uuid[])",
            )
            .bind(agent)
            .bind(customers)
            .execute(db)
            .await
            .unwrap();
        }
        let token = crate::auth::sign_in(db, email, "pw", crate::auth::tests::now())
            .await
            .unwrap()
            .unwrap();
        Client {
            state: AppState::for_tests(db),
            cookie: format!("{}={token}", crate::auth::SESSION_COOKIE),
            bearer: None,
            agent,
        }
    }

    /// A client nobody signed in with, of the core in `state`.
    pub fn anonymous(state: AppState) -> Client {
        Client {
            state,
            cookie: String::new(),
            bearer: None,
            agent: Uuid::nil(),
        }
    }

    /// A browser that sends `cookie` (`name=value`) to the core of `state`.
    pub fn with_cookie(state: AppState, cookie: &str) -> Client {
        Client {
            state,
            cookie: cookie.to_owned(),
            bearer: None,
            agent: Uuid::nil(),
        }
    }

    /// The requester with the address `address`, signed in to the portal with it.
    pub async fn requester(db: &PgPool, address: &str) -> Client {
        let requester: Uuid =
            sqlx::query_scalar("SELECT requester_id FROM requester_addresses WHERE address = $1")
                .bind(address)
                .fetch_one(db)
                .await
                .unwrap();
        let token = crate::portal::open_session(db, requester, address, crate::auth::tests::now())
            .await
            .unwrap();
        Client::with_cookie(
            AppState::for_tests(db),
            &format!("{}={token}", crate::portal::SESSION_COOKIE),
        )
    }

    /// The same agent, signed in to the core of `state`.
    pub fn in_state(self, state: AppState) -> Client {
        Client { state, ..self }
    }

    /// A client that authenticates with an add-on's bearer token instead of a session.
    pub fn new_with_token(db: &PgPool, token: &str, agent: Uuid) -> Client {
        Client {
            state: AppState::for_tests(db),
            cookie: String::new(),
            bearer: Some(token.to_owned()),
            agent,
        }
    }

    pub async fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (status, _, json) = self.call_with_headers(method, uri, body).await;
        (status, json)
    }

    /// What a call with `body` answers, which must be `expected`.
    pub async fn does(&self, method: &str, uri: &str, body: Value, expected: StatusCode) -> Value {
        let (status, answer) = self.call(method, uri, Some(body)).await;
        assert_eq!(status, expected, "{method} {uri}: {answer}");
        answer
    }

    /// The agent moves ticket `number` to `state`, to Waiting for the customer and to Resolved with its
    /// solution: a reply, or a note on a ticket without a requester. One closed is resolved first.
    pub async fn moves(&self, number: i64, state: &str) {
        if state == "resolved" {
            return self.solves(number, "It is fixed.").await;
        }
        if state == "closed" {
            let ticket = self.get(&format!("/api/tickets/{number}")).await;
            if ticket["state"] != "resolved" {
                self.solves(number, "It is fixed.").await;
            }
        }
        let uri = format!("/api/tickets/{number}/state");
        self.does("PUT", &uri, state_change(state), StatusCode::NO_CONTENT)
            .await;
    }

    /// The agent moves ticket `number` to `state` with nothing written, as was done before a ticket was
    /// resolved only with its solution and closed only once resolved: such tickets stay as they are.
    pub async fn moves_as_before(&self, number: i64, state: &str) {
        let state: crate::tickets::TicketState = serde_json::from_value(state.into()).unwrap();
        let waiting = state == crate::tickets::TicketState::Waiting;
        let reason = waiting.then_some(crate::waiting::WaitingReason::Customer);
        let to = crate::waiting::NewState::asked(state, reason, None).unwrap();
        let AppState { db, clock, .. } = &self.state;
        let agent = match self.agent {
            // Known by its session only.
            agent if agent.is_nil() => self.get("/api/session").await["id"].clone(),
            agent => serde_json::json!(agent),
        };
        let agent = serde_json::from_value(agent).unwrap();
        crate::tickets::set_state_as_before(db, clock, number, to, agent)
            .await
            .unwrap();
    }

    /// The agent resolves ticket `number` with the solution `body`: a reply, or a note on a ticket
    /// without a requester.
    pub async fn solves(&self, number: i64, body: &str) {
        let uri = format!("/api/tickets/{number}");
        let (uri, solution, done) = if self.get(&uri).await["requester"].is_null() {
            let note = serde_json::json!({"body": body, "resolve": true});
            (format!("{uri}/notes"), note, StatusCode::CREATED)
        } else {
            let reply = serde_json::json!({"body": body, "then": "resolved"});
            (format!("{uri}/replies"), reply, StatusCode::ACCEPTED)
        };
        self.does("POST", &uri, solution, done).await;
    }

    /// The requester writes on their ticket `number` in the portal.
    pub async fn writes_in_the_portal(&self, number: i64) {
        let uri = format!("/api/portal/tickets/{number}/messages");
        let body = serde_json::json!({"body": "It still jams."});
        let answer = self.does("POST", &uri, body, StatusCode::CREATED).await;
        assert_eq!(answer["number"], number);
    }

    /// As [`Client::call`], with the headers of the answer.
    pub async fn call_with_headers(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
    ) -> (StatusCode, axum::http::HeaderMap, Value) {
        self.send(method, uri, body, &HeaderMap::new()).await
    }

    /// The file `uri` gives, with the headers of the answer: a body that is not JSON.
    pub async fn download(&self, uri: &str) -> (StatusCode, HeaderMap, Vec<u8>) {
        let request = Request::get(uri)
            .header(header::COOKIE, &self.cookie)
            .extension(connection_from("192.0.2.1"));
        let response = router(self.state.clone())
            .oneshot(request.body(Body::empty()).unwrap())
            .await
            .unwrap();
        let (status, headers) = (response.status(), response.headers().clone());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, headers, bytes.into())
    }

    /// As [`Client::call`] without a body, with the request header `name: value`.
    pub async fn call_with_extra_header(
        &self,
        method: &str,
        uri: &str,
        name: &str,
        value: &str,
    ) -> (StatusCode, Value) {
        let mut headers = HeaderMap::new();
        headers.insert(HeaderName::try_from(name).unwrap(), value.parse().unwrap());
        let (status, _, json) = self.send(method, uri, None, &headers).await;
        (status, json)
    }

    async fn send(
        &self,
        method: &str,
        uri: &str,
        body: Option<Value>,
        extra_headers: &HeaderMap,
    ) -> (StatusCode, HeaderMap, Value) {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::COOKIE, &self.cookie)
            .extension(connection_from("192.0.2.1"));
        for (name, value) in extra_headers {
            request = request.header(name, value);
        }
        if let Some(token) = &self.bearer {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        let body = match body {
            Some(json) => {
                request = request.header(header::CONTENT_TYPE, "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        let response = router(self.state.clone())
            .oneshot(request.body(body).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap_or(Value::Null)
        };
        (status, headers, json)
    }

    pub async fn get(&self, uri: &str) -> Value {
        let (status, json) = self.call("GET", uri, None).await;
        assert_eq!(status, StatusCode::OK, "GET {uri}: {json}");
        json
    }
}

/// What the server records of a connection from `address`.
fn connection_from(address: &str) -> ConnectInfo<SocketAddr> {
    ConnectInfo(SocketAddr::new(address.parse().unwrap(), 50000))
}

/// What a sign-in through the API answers: status, body and `Retry-After`.
struct SignInAnswer {
    status: StatusCode,
    body: Value,
    retry_after: Option<String>,
}

/// Signs in through the API on a connection from `from` that carries the `X-Forwarded-For`
/// lines `forwarded`.
async fn sign_in_from(
    state: &AppState,
    from: &str,
    forwarded: &[&str],
    email: &str,
    password: &str,
) -> SignInAnswer {
    let body = serde_json::json!({"email": email, "password": password});
    let (status, headers, bytes) = post_from(state, from, forwarded, "/api/session", body).await;
    let retry_after = headers
        .get(header::RETRY_AFTER)
        .map(|v| v.to_str().unwrap().to_owned());
    SignInAnswer {
        status,
        body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        retry_after,
    }
}

/// Posts `body` to `uri` on a connection from `from` that carries the `X-Forwarded-For` lines
/// `forwarded`: the status, headers and body of the answer, as they came.
async fn post_from(
    state: &AppState,
    from: &str,
    forwarded: &[&str],
    uri: &str,
    body: Value,
) -> (StatusCode, axum::http::HeaderMap, axum::body::Bytes) {
    let mut request = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json")
        .extension(connection_from(from));
    for line in forwarded {
        request = request.header("x-forwarded-for", *line);
    }
    let response = router(state.clone())
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, headers, bytes)
}

/// The answer to an attempt refused for too many failures: the same for every account, known
/// or not, so that it does not tell which e-mails are agents'.
fn assert_refused(answer: &SignInAnswer) {
    assert_eq!(
        answer.status,
        StatusCode::TOO_MANY_REQUESTS,
        "{}",
        answer.body
    );
    assert_eq!(
        answer.body,
        serde_json::json!({"error": "Too many failed sign-ins: try again later."})
    );
    assert!(answer.retry_after.is_some());
}

#[sqlx::test]
async fn repeated_failed_sign_ins_are_refused_for_known_and_unknown_accounts_alike(db: PgPool) {
    let api = Client::new(&db).await;
    let state = &api.state;
    for _ in 0..9 {
        let answer = sign_in_from(state, "203.0.113.7", &[], "marco@northgate.test", "guess").await;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
    }
    // The four attempts past the limit waited, without the test waiting.
    assert_eq!(
        state.sign_in_limits.clock().sleeps(),
        [1, 2, 4, 8].map(std::time::Duration::from_secs)
    );
    let right = sign_in_from(state, "198.51.100.4", &[], "Marco@Northgate.test", "pw").await;
    assert_refused(&right);
    assert_eq!(right.retry_after.as_deref(), Some("892"));
    // From the guessing address, any account is refused.
    assert_refused(&sign_in_from(state, "203.0.113.7", &[], "nobody@northgate.test", "pw").await);

    // An e-mail that is no agent's is counted the same way, and no agent is made for it.
    for n in 1..=9 {
        let from = format!("198.51.100.{n}");
        sign_in_from(state, &from, &[], "ghost@northgate.test", "guess").await;
    }
    assert_refused(&sign_in_from(state, "192.0.2.77", &[], "ghost@northgate.test", "pw").await);
    let agents: i64 = sqlx::query_scalar("SELECT count(*) FROM agents WHERE email LIKE 'ghost%'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(agents, 0);

    // A window after the last failure, the right password signs in again.
    state
        .sign_in_limits
        .clock()
        .advance(std::time::Duration::from_secs(15 * 60));
    let again = sign_in_from(state, "198.51.100.4", &[], "marco@northgate.test", "pw").await;
    assert_eq!(again.status, StatusCode::NO_CONTENT);
}

/// An agent without a local password is answered as a wrong password is, and the attempt counts
/// as a failure; signed in through the identity provider, they are told they have none.
#[sqlx::test]
async fn an_agent_without_a_local_password_cannot_sign_in_with_one_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let state = &api.state;
    let vera = crate::auth::tests::agent_without_local_password(&db, "vera.lind@example.com").await;
    let none = sign_in_from(state, "203.0.113.7", &[], "vera.lind@example.com", "guess").await;
    let wrong = sign_in_from(state, "203.0.113.8", &[], "marco@northgate.test", "guess").await;
    assert_eq!(none.status, StatusCode::UNAUTHORIZED);
    assert_eq!((none.status, &none.body), (wrong.status, &wrong.body));
    for _ in 1..9 {
        sign_in_from(state, "203.0.113.7", &[], "vera.lind@example.com", "").await;
    }
    assert_refused(&sign_in_from(state, "198.51.100.4", &[], "vera.lind@example.com", "x").await);

    let token = crate::auth::open_session(
        &db,
        vera,
        crate::auth::OpenedWith::OpenIdConnect,
        None,
        crate::auth::tests::now(),
    )
    .await
    .unwrap();
    let vera = Client {
        cookie: format!("{}={token}", crate::auth::SESSION_COOKIE),
        ..Client::anonymous(state.clone())
    };
    assert_eq!(vera.get("/api/session").await["has_local_password"], false);
    assert_eq!(api.get("/api/session").await["has_local_password"], true);
    let change = serde_json::json!({"current_password": "", "new_password": "a long new password"});
    let (status, _) = vera
        .call("PUT", "/api/session/password", Some(change))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// With no trusted proxy, `X-Forwarded-For` is the client's own writing: a client cannot pick
/// the address it is counted under.
#[sqlx::test]
async fn x_forwarded_for_is_ignored_from_a_connection_that_is_no_trusted_proxy(db: PgPool) {
    let api = Client::new(&db).await;
    let state = AppState {
        trusted_proxies: super::parse_proxies("192.0.2.10").unwrap(),
        ..api.state.clone()
    };
    for n in 1..=9 {
        let forwarded = format!("203.0.113.{n}");
        let email = format!("guess{n}@northgate.test");
        sign_in_from(&state, "198.51.100.4", &[&forwarded], &email, "guess").await;
    }
    assert_refused(
        &sign_in_from(
            &state,
            "198.51.100.4",
            &["203.0.113.99"],
            "marco@northgate.test",
            "pw",
        )
        .await,
    );
}

#[sqlx::test]
async fn behind_a_trusted_proxy_clients_are_counted_under_their_forwarded_addresses(db: PgPool) {
    let api = Client::new(&db).await;
    let state = AppState {
        trusted_proxies: super::parse_proxies("192.0.2.0/24").unwrap(),
        ..api.state.clone()
    };
    for n in 1..=9 {
        let email = format!("guess{n}@northgate.test");
        sign_in_from(&state, "192.0.2.10", &["203.0.113.7"], &email, "guess").await;
    }
    // The leftmost entry is whatever the client wrote: it does not get the client out.
    let spoofed = "203.0.113.8, 203.0.113.7";
    assert_refused(
        &sign_in_from(
            &state,
            "192.0.2.10",
            &[spoofed],
            "marco@northgate.test",
            "pw",
        )
        .await,
    );
    let other = sign_in_from(
        &state,
        "192.0.2.10",
        &["203.0.113.8"],
        "marco@northgate.test",
        "pw",
    )
    .await;
    assert_eq!(other.status, StatusCode::NO_CONTENT);
}

/// With local sign-in off, the sign-in page learns that it offers the identity provider only,
/// sessions opened with a password have ended, and a password is refused before it is checked:
/// the same answer for every account, known or not, right password or wrong, and no failure
/// counted.
#[sqlx::test]
async fn with_local_sign_in_off_a_password_is_refused_the_same_way_for_every_account(db: PgPool) {
    let api = Client::new(&db).await;
    let settings = crate::oidc::Settings {
        issuer: Some("https://login.example.com/realms/staff".to_owned()),
        client_id: Some("helpdesk".to_owned()),
        client_secret: crate::secret::OidcClientSecret::given("invented-secret"),
        label: Some("Northgate".to_owned()),
        authorized_group: None,
        group_claim: "groups".to_owned(),
    };
    let provider =
        crate::oidc::Config::from_settings(settings, Some("https://helpdesk.example.com"))
            .unwrap()
            .unwrap();
    let state = AppState {
        identity_provider: Some(crate::oidc::Provider::new(provider).unwrap()),
        ..api.state.clone()
    };
    let anonymous = Client::anonymous(state.clone());
    let (_, options) = anonymous.call("GET", "/api/session/options", None).await;
    assert_eq!(options["local_sign_in"], true);

    crate::local_sign_in::switch_off(&db, true).await.unwrap();
    let (status, _) = api.call("GET", "/api/session", None).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "the password session ended"
    );
    let (status, options) = anonymous.call("GET", "/api/session/options", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        options,
        serde_json::json!({"identity_provider": {"label": "Northgate"}, "local_sign_in": false})
    );

    for (email, password) in [
        ("marco@northgate.test", "pw"),
        ("marco@northgate.test", "guess"),
        ("ghost@northgate.test", "guess"),
    ] {
        for _ in 0..10 {
            let answer = sign_in_from(&state, "203.0.113.7", &[], email, password).await;
            assert_eq!(
                answer.status,
                StatusCode::FORBIDDEN,
                "{email}: {}",
                answer.body
            );
            assert_eq!(
                answer.body,
                serde_json::json!({
                    "error": "Local sign-in is off: sign in through the identity provider.",
                    "code": "local_sign_in_off"
                })
            );
        }
    }
    let counted: i64 = sqlx::query_scalar("SELECT count(*) FROM sign_in_failures")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(counted, 0);
}

/// An installation with local sign-in off whose identity provider cannot be reached is recovered
/// with the command line alone: local sign-in switched back on, a password set, and the agent
/// signs in with it.
#[sqlx::test]
async fn local_sign_in_off_and_an_unreachable_provider_are_recovered_with_the_command_line(
    db: PgPool,
) {
    let api = Client::new(&db).await;
    // Configured, but nothing answers there: a closed port on this machine.
    let settings = crate::oidc::Settings {
        issuer: Some("http://127.0.0.1:9/realms/staff".to_owned()),
        client_id: Some("helpdesk".to_owned()),
        client_secret: crate::secret::OidcClientSecret::given("invented-secret"),
        label: Some("Northgate".to_owned()),
        authorized_group: None,
        group_claim: "groups".to_owned(),
    };
    let public_url = "http://127.0.0.1:8080".to_owned();
    let config = crate::oidc::Config::from_settings(settings.clone(), Some(&public_url))
        .unwrap()
        .unwrap();
    let state = AppState {
        identity_provider: Some(crate::oidc::Provider::new(config).unwrap()),
        ..api.state.clone()
    };
    use crate::cli::{LocalSignIn, SignInCommand};
    let switch = |switch| SignInCommand::Local {
        switch: Some(switch),
    };
    let off = LocalSignIn::Off {
        provider: Box::new(crate::cli::IdentityProviderArgs {
            identity_provider: settings,
            public_url: Some(public_url),
        }),
    };
    crate::cli::sign_in(&db, switch(off), &mut Vec::new())
        .await
        .unwrap();

    // Nobody gets in: the password is refused, and the provider cannot be reached.
    let refused = sign_in_from(&state, "192.0.2.1", &[], "marco@northgate.test", "pw").await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert_eq!(refused.body["code"], "local_sign_in_off");
    let begin = Request::get("/api/session/identity-provider")
        .extension(connection_from("192.0.2.1"))
        .body(Body::empty())
        .unwrap();
    let begun = router(state.clone()).oneshot(begin).await.unwrap();
    assert_eq!(begun.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        begun.headers()[header::LOCATION],
        "/?sign_in_error=failed",
        "the provider cannot be reached"
    );

    // The command line alone lets the administrator in again.
    crate::cli::sign_in(&db, switch(LocalSignIn::On), &mut Vec::new())
        .await
        .unwrap();
    let password = "a fresh password for Marco";
    let set_password = crate::cli::AgentCommand::SetPassword {
        email: "marco@northgate.test".to_owned(),
        password: crate::secret::AgentPassword::given(password),
    };
    crate::cli::agent(&db, set_password).await.unwrap();
    let signed_in = sign_in_from(&state, "192.0.2.1", &[], "marco@northgate.test", password).await;
    assert_eq!(
        signed_in.status,
        StatusCode::NO_CONTENT,
        "{}",
        signed_in.body
    );
}

fn numbers(list: &Value) -> Vec<i64> {
    let mut n: Vec<i64> = list
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["number"].as_i64().unwrap())
        .collect();
    n.sort();
    n
}

#[sqlx::test]
async fn tickets_can_be_filtered(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let a = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;
    let b = testing::ticket(&db, brightfield, None, "b@brightfield.test").await;
    let c = testing::ticket(&db, harbor, None, "c@harbor.test").await;
    testing::set_state(&db, b, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    sqlx::query("UPDATE tickets SET assignee_id = $2 WHERE number = $1")
        .bind(c)
        .bind(api.agent)
        .execute(&db)
        .await
        .unwrap();

    assert_eq!(numbers(&api.get("/api/tickets").await), [a, b, c]);
    assert_eq!(
        numbers(&api.get("/api/tickets?state=open,waiting").await),
        [a, c]
    );
    assert_eq!(numbers(&api.get("/api/tickets?assignee=me").await), [c]);
    assert_eq!(
        numbers(&api.get("/api/tickets?assignee=none").await),
        [a, b]
    );
    assert_eq!(
        numbers(&api.get(&format!("/api/tickets?customer={harbor}")).await),
        [c]
    );
    assert_eq!(numbers(&api.get("/api/tickets?q=ADA%40bright").await), [a]);
    assert_eq!(numbers(&api.get("/api/tickets?q=harbor").await), [c]);
    assert_eq!(
        numbers(&api.get(&format!("/api/tickets?q=%23{b}")).await),
        [b]
    );
    assert_eq!(
        numbers(&api.get("/api/tickets?q=100%25").await),
        Vec::<i64>::new()
    );

    let (status, json) = api.call("GET", "/api/tickets?state=pending", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(json["error"], "Unknown ticket state \"pending\".");
}

/// Tickets are listed with the sites they are at and filtered by one, retired sites included: a
/// closed ticket stays at the site it was closed at.
#[sqlx::test]
async fn tickets_are_listed_with_their_sites_and_filtered_by_site(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
        .await
        .unwrap();
    let lab = crate::sites::create(&db, brightfield, "Lab", "Via del Glicine 3")
        .await
        .unwrap();
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let at_head = crate::requesters::RequesterDetails {
        site_id: Some(head),
        ..Default::default()
    };
    crate::requesters::update(&db, ada, &at_head).await.unwrap();
    let printer = testing::asset_kind(&db, "Printer").await;
    let printer_2f = crate::catalog::create_asset(
        &db,
        brightfield,
        &testing::asset_details(printer, "Printer 2F", None, Some(lab), None),
    )
    .await
    .unwrap();
    let hers = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;
    let printers = testing::ticket(&db, brightfield, None, "b@brightfield.test").await;
    crate::catalog::link_asset(&db, printers, printer_2f, true)
        .await
        .unwrap();
    let nowhere = testing::ticket(&db, brightfield, None, "c@brightfield.test").await;
    let closed = testing::ticket(&db, brightfield, Some(ada), "d@brightfield.test").await;
    testing::set_state(&db, closed, crate::tickets::TicketState::Closed)
        .await
        .unwrap();
    crate::sites::retire(&db, head).await.unwrap();

    let list = api.get("/api/tickets").await;
    let sites_of = |n: i64| -> Vec<String> {
        let ticket = list
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["number"] == n)
            .unwrap();
        ticket["sites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(
        sites_of(hers),
        Vec::<String>::new(),
        "she left the retired site"
    );
    assert_eq!(sites_of(printers), ["Lab"]);
    assert_eq!(sites_of(nowhere), Vec::<String>::new());
    assert_eq!(sites_of(closed), ["Head office"]);

    assert_eq!(
        numbers(&api.get(&format!("/api/tickets?site={lab}")).await),
        [printers]
    );
    assert_eq!(
        numbers(&api.get(&format!("/api/tickets?site={head}")).await),
        [closed],
        "a retired site"
    );
    let (status, _) = api.call("GET", "/api/tickets?site=lab", None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[sqlx::test]
async fn the_api_refuses_requests_without_a_session(db: PgPool) {
    let api = Client {
        cookie: String::new(),
        ..Client::new(&db).await
    };
    let (status, _) = api.call("GET", "/api/tickets", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test]
async fn assets_and_services_are_linked_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let n = testing::ticket(&db, brightfield, None, "a@brightfield.test").await;
    let computer = testing::asset_kind(&db, "Computer").await;

    let (status, created) = api
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/assets"),
            Some(serde_json::json!({"kind_id": computer, "name": "PC-0042"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let asset = created["id"].as_str().unwrap().to_owned();
    let (_, service) = api
        .call(
            "POST",
            "/api/services",
            Some(serde_json::json!({"name": "Hosted mail"})),
        )
        .await;
    let service = service["id"].as_str().unwrap().to_owned();

    let (status, refused) = api
        .call("PUT", &format!("/api/tickets/{n}/services/{service}"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The customer Brightfield does not use the service Hosted mail."
    );
    for (method, uri) in [
        (
            "PUT",
            format!("/api/services/{service}/customers/{brightfield}"),
        ),
        ("PUT", format!("/api/tickets/{n}/services/{service}")),
        ("PUT", format!("/api/tickets/{n}/assets/{asset}")),
    ] {
        let (status, json) = api.call(method, &uri, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{method} {uri}: {json}");
    }
    let ticket = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(ticket["assets"][0]["name"], "PC-0042");
    assert_eq!(ticket["assets"][0]["kind"], "Computer");
    assert_eq!(ticket["services"][0]["name"], "Hosted mail");
}

/// Agents who manage the catalog set and clear an asset's serial number, site and holder; the
/// customer's assets, and the requester's page, show where each asset is and who holds it.
#[sqlx::test]
async fn an_asset_s_details_are_set_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let cataloguer = role_with(&db, "Cataloguer", &[Permission::ManageCatalog]).await;
    let api = Client::with_role(&db, "carla@northgate.test", cataloguer).await;
    let manager = role_with(&db, "Manager", &[Permission::ManageCustomers]).await;
    let manager = Client::with_role(&db, "mara@northgate.test", manager).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
        .await
        .unwrap();
    let lab = crate::sites::create(&db, brightfield, "Lab", "Via del Glicine 3")
        .await
        .unwrap();
    let quay = crate::sites::create(&db, harbor, "Quay office", "Molo delle Reti 2")
        .await
        .unwrap();
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let at_lab = crate::requesters::RequesterDetails {
        name: Some("Ada Ferrini".into()),
        site_id: Some(lab),
        ..Default::default()
    };
    crate::requesters::update(&db, ada, &at_lab).await.unwrap();
    let laptop = crate::asset_kinds::create(&db, "Laptop", true, AssetKindIcon::Generic)
        .await
        .unwrap();

    let assets = format!("/api/customers/{brightfield}/assets");
    let (status, created) = api
        .call(
            "POST",
            &assets,
            Some(serde_json::json!({
                "kind_id": laptop, "name": "PC-0042", "serial_number": "SN-0042",
                "site_id": head, "holder_id": ada
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let pc = created["id"].as_str().unwrap().to_owned();
    let listed = api.get(&assets).await;
    let asset = &listed[0];
    assert_eq!(asset["serial_number"], "SN-0042");
    assert_eq!(asset["moves_with_holder"], true);
    assert_eq!(asset["site"]["name"], "Head office");
    assert_eq!(
        asset["holder"],
        serde_json::json!({"id": ada, "name": "Ada Ferrini", "address": "ada@brightfield.test"})
    );
    assert_eq!(asset["at_site"]["name"], "Lab", "with its holder");
    let page = api.get(&format!("/api/requesters/{ada}")).await;
    assert_eq!(page["held_assets"][0]["name"], "PC-0042");
    let preview = api
        .get(&format!(
            "/api/requesters/{ada}/move-preview?customer_id={harbor}"
        ))
        .await;
    assert_eq!(preview["held_assets"][0]["name"], "PC-0042");

    let asset = format!("/api/assets/{pc}");
    let elsewhere = serde_json::json!({"kind_id": laptop, "name": "PC-0042", "site_id": quay});
    let (status, json) = api.call("PUT", &asset, Some(elsewhere)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["error"],
        "The site is not one of the asset's customer."
    );
    let cleared = serde_json::json!({"kind_id": laptop, "name": "PC-0042"});
    let (status, json) = manager.call("PUT", &asset, Some(cleared.clone())).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the holder is part of the catalog: {json}"
    );
    let (status, json) = api.call("PUT", &asset, Some(cleared)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let listed = api.get(&assets).await;
    for field in ["serial_number", "site", "holder", "at_site"] {
        assert_eq!(listed[0][field], Value::Null, "{field} cleared");
    }
}

/// Add-ons that read a customer's assets get their serial number and own site, which an add-on
/// can be the source of, but are not told who holds them, nor where their holder is.
#[sqlx::test]
async fn add_ons_read_an_asset_s_serial_number_and_site_but_not_its_holder(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
        .await
        .unwrap();
    let lab = crate::sites::create(&db, brightfield, "Lab", "Via del Glicine 3")
        .await
        .unwrap();
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let at_lab = crate::requesters::RequesterDetails {
        site_id: Some(lab),
        ..Default::default()
    };
    crate::requesters::update(&db, ada, &at_lab).await.unwrap();
    let laptop = crate::asset_kinds::create(&db, "Laptop", true, AssetKindIcon::Generic)
        .await
        .unwrap();
    let fields = crate::catalog::AssetFields {
        serial_number: Some("SN-0042".into()),
        site_id: Some(head),
        holder_id: Some(ada),
        ..testing::asset_fields(laptop, "PC-0042")
    };
    crate::catalog::create_asset(&db, brightfield, &fields)
        .await
        .unwrap();
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::DIRECTORY_READ.into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &reader.token, api.agent);

    let seen = bot
        .get(&format!("/api/addon/customers/{brightfield}/assets"))
        .await;
    assert_eq!(seen[0]["name"], "PC-0042");
    assert_eq!(seen[0]["serial_number"], "SN-0042");
    assert_eq!(
        seen[0]["site"],
        serde_json::json!({"id": head, "name": "Head office"})
    );
    assert!(seen[0].get("holder").is_none(), "{seen}");
    for hidden in [ada.to_string(), lab.to_string(), "Lab\"".into()] {
        assert!(!seen.to_string().contains(&hidden), "{hidden} in {seen}");
    }
}

#[sqlx::test]
async fn asset_kinds_are_managed_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;

    let (status, created) = api
        .call(
            "POST",
            "/api/asset-kinds",
            Some(serde_json::json!({"name": "Laptop", "moves_with_holder": true})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let laptop = created["id"].as_str().unwrap().to_owned();
    let (status, json) = api
        .call(
            "POST",
            "/api/asset-kinds",
            Some(serde_json::json!({"name": "laptop", "moves_with_holder": false})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["error"],
        "There is already an asset kind called Laptop."
    );
    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/asset-kinds/{laptop}"),
            Some(serde_json::json!({"name": "Notebook", "moves_with_holder": true})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert_eq!(
        api.get("/api/asset-kinds").await,
        serde_json::json!([{
            "id": laptop, "name": "Notebook", "moves_with_holder": true, "icon": "generic"
        }])
    );

    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/assets"),
            Some(serde_json::json!({"kind_id": Uuid::new_v4(), "name": "PC-0042"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{json}");
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/assets"),
            Some(serde_json::json!({"kind_id": laptop, "name": "PC-0042"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{json}");

    // Add-ons keep reading an asset's kind by its name.
    let addon = crate::addons::register(
        &db,
        "assistant",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::DIRECTORY_READ.into()],
    )
    .await
    .unwrap();
    let as_addon = Client {
        cookie: String::new(),
        ..Client::new_with_token(&db, &addon.token, api.agent)
    };
    let (status, assets) = as_addon
        .call(
            "GET",
            &format!("/api/addon/customers/{brightfield}/assets"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{assets}");
    assert_eq!(assets[0]["kind"], "Notebook");
    assert_eq!(assets[0]["name"], "PC-0042");
}

#[sqlx::test]
async fn an_addon_calls_with_its_token_and_receives_messages(db: PgPool) {
    let api = Client::new(&db).await;
    let addon = crate::addons::register(
        &db,
        "assistant",
        "http://127.0.0.1:9",
        &[crate::addons::MESSAGE_RECEIVED.into()],
        &[],
    )
    .await
    .unwrap();
    let as_addon = Client {
        cookie: String::new(),
        ..Client::new_with_token(&db, &addon.token, api.agent)
    };
    let (status, me) = as_addon.call("GET", "/api/addon/whoami", None).await;
    assert_eq!(status, StatusCode::OK, "{me}");
    assert_eq!(me["name"], "assistant");
    // An agent's session is not an add-on's token.
    let (status, _) = api.call("GET", "/api/addon/whoami", None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // A routed message is recorded as an event for the add-on.
    let raw = b"From: Ada <ada@elsewhere.test>\r\nMessage-ID: <e1@elsewhere.test>\r\nSubject: Printer\r\n\r\nIt jams.\r\n";
    let mut tx = db.begin().await.unwrap();
    crate::mail::store(&mut tx, &crate::clock::Clock::system(), 1, raw)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (kind, subject, pending): (String, String, i64) = sqlx::query_as(
        "SELECT e.kind, e.data->>'subject',
                (SELECT count(*) FROM event_deliveries d WHERE d.event_id = e.id)
         FROM events e",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        (kind.as_str(), subject.as_str(), pending),
        ("message.received", "Printer", 1)
    );
}

/// An agent moving a ticket through the API reaches the add-ons registered for
/// `ticket.state_changed`, signed, and no other add-on; a delivery the add-on fails is retried
/// with the same event. Receiving the event needs no scope; reading the ticket afterwards needs
/// `tickets:read`, as always.
#[sqlx::test]
async fn an_addon_receives_the_changes_of_a_ticket_s_state(db: PgPool) {
    use axum::{body::Bytes, http::HeaderMap, routing::post};
    use std::sync::{Arc, Mutex};
    type Seen = Arc<Mutex<Vec<(HeaderMap, Bytes)>>>;
    let seen: Seen = Arc::default();
    // The add-on fails the first delivery and takes the next.
    let fake = axum::Router::new().route(
        "/events",
        post({
            let seen = seen.clone();
            move |headers: HeaderMap, body: Bytes| async move {
                let mut seen = seen.lock().unwrap();
                seen.push((headers, body));
                if seen.len() == 1 {
                    StatusCode::INTERNAL_SERVER_ERROR
                } else {
                    StatusCode::OK
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, fake).await });

    let api = Client::new(&db).await;
    let watchtower = crate::addons::register(
        &db,
        "watchtower",
        &url,
        &[crate::addons::TICKET_STATE_CHANGED.into()],
        &[],
    )
    .await
    .unwrap();
    crate::addons::register(
        &db,
        "assistant",
        &url,
        &[crate::addons::TICKET_OPENED.into()],
        &[],
    )
    .await
    .unwrap();
    let brightfield = testing::customer(&db, "Brightfield").await;
    let n = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;

    api.moves(n, "resolved").await;
    let (status, _) = api
        .call(
            "PUT",
            &format!("/api/tickets/{n}/state"),
            Some(serde_json::json!({ "state": "resolved" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "the same state again");

    let client = crate::addons::http_client().unwrap();
    assert_eq!(
        crate::addons::deliver_due(&db, &client).await.unwrap(),
        0,
        "the add-on failed it"
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        1,
        "one event, for watchtower only"
    );
    assert_eq!(
        crate::addons::deliver_due(&db, &client).await.unwrap(),
        0,
        "not retried before its delay"
    );
    sqlx::query("UPDATE event_deliveries SET next_attempt_at = now()")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(crate::addons::deliver_due(&db, &client).await.unwrap(), 1);
    let attempts: i32 =
        sqlx::query_scalar("SELECT attempts FROM event_deliveries WHERE delivered_at IS NOT NULL")
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(attempts, 2);
    let (headers, body) = seen.lock().unwrap().pop().unwrap();
    let (_, failed) = seen.lock().unwrap().pop().unwrap();
    assert_eq!(failed, body, "the same event again");
    let timestamp: u64 = headers[crate::addons::HEADER_TIMESTAMP]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(
        headers[crate::addons::HEADER_SIGNATURE].to_str().unwrap(),
        crate::addons::signature(&watchtower.event_secret, timestamp, &body)
    );
    let envelope: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(envelope["kind"], "ticket.state_changed");
    assert_eq!(
        envelope["data"],
        serde_json::json!({"ticket_number": n, "old_state": "open", "new_state": "resolved",
            "changed_by": {"kind": "agent", "agent": {"id": api.agent, "name": "marco"}}})
    );

    let bot = Client::new_with_token(&db, &watchtower.token, api.agent);
    let (status, refused) = bot
        .call("GET", &format!("/api/addon/tickets/{n}"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The add-on watchtower lacks the scope tickets:read."
    );
}

#[sqlx::test]
async fn an_addon_proposes_and_an_agent_accepts(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let message = testing::inbox_message(&db, "ada@brightfield.test").await;
    let limited = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into()],
    )
    .await
    .unwrap();
    let assistant = crate::addons::register(
        &db,
        "assistant",
        "http://127.0.0.1:9",
        &[],
        &["proposals:write".into(), "directory:read".into()],
    )
    .await
    .unwrap();
    let proposal = serde_json::json!({
        "message_id": message,
        "content": {"kind": "triage", "action": "open_ticket", "customer_id": brightfield},
        "rationale": "The sender writes from Brightfield's domain."
    });

    let reader = Client::new_with_token(&db, &limited.token, api.agent);
    let (status, refused) = reader
        .call("POST", "/api/addon/proposals", Some(proposal.clone()))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The add-on reader lacks the scope proposals:write."
    );

    let bot = Client::new_with_token(&db, &assistant.token, api.agent);
    let customers = bot.get("/api/addon/customers").await;
    let n = testing::ticket(&db, brightfield, None, "n@brightfield.test").await;
    crate::tickets::add_note(
        &db,
        &crate::clock::Clock::system(),
        n,
        api.agent,
        "Internal: the customer is late paying.",
    )
    .await
    .unwrap();
    let (_, refused) = bot
        .call("GET", &format!("/api/addon/tickets/{n}"), None)
        .await;
    assert_eq!(
        refused["error"],
        "The add-on assistant lacks the scope tickets:read."
    );
    let full = crate::addons::register(
        &db,
        "full",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into()],
    )
    .await
    .unwrap();
    let seen = Client::new_with_token(&db, &full.token, api.agent)
        .get(&format!("/api/addon/tickets/{n}"))
        .await;
    assert!(
        seen["timeline"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["kind"] != "note"),
        "notes never reach add-ons: {seen}"
    );
    assert_eq!(customers[0]["name"], "Brightfield");
    let (status, created) = bot
        .call("POST", "/api/addon/proposals", Some(proposal))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");

    let inbox = api.get("/api/inbox").await;
    let shown = &inbox[0]["proposal"];
    assert_eq!(shown["customer_name"], "Brightfield");
    assert_eq!(shown["addon"], "assistant");
    let id = shown["id"].as_str().unwrap();
    let (status, accepted) = api
        .call("POST", &format!("/api/proposals/{id}/accept"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    let number = accepted["ticket_number"].as_i64().unwrap();
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["customer"]["name"], "Brightfield");
    assert_eq!(ticket["priority"], "normal");
    assert!(api.get("/api/inbox").await.as_array().unwrap().is_empty());
}

/// A request body that the extractors accept, built from the OpenAPI schema: every property
/// filled with a plain value of its type.
fn sample(spec: &Value, schema: &Value) -> Value {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let name = reference.rsplit('/').next().unwrap();
        return sample(spec, &spec["components"]["schemas"][name]);
    }
    if let Some(values) = schema.get("enum").and_then(Value::as_array) {
        return values[0].clone();
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(first) = schema.get(key).and_then(|list| list.get(0)) {
            return sample(spec, first);
        }
    }
    let kind = match &schema["type"] {
        Value::String(kind) => kind.clone(),
        Value::Array(kinds) => kinds
            .iter()
            .filter_map(Value::as_str)
            .find(|kind| *kind != "null")
            .unwrap_or("null")
            .to_owned(),
        _ => "object".to_owned(),
    };
    match kind.as_str() {
        "object" => Value::Object(
            schema["properties"]
                .as_object()
                .map(|properties| {
                    properties
                        .iter()
                        .map(|(name, property)| (name.clone(), sample(spec, property)))
                        .collect()
                })
                .unwrap_or_default(),
        ),
        "array" => Value::Array(Vec::new()),
        "string" if schema["format"] == "uuid" => Value::String(Uuid::nil().to_string()),
        "string" => Value::String("someone@example.com".into()),
        "integer" | "number" => Value::from(1),
        "boolean" => Value::Bool(true),
        _ => Value::Null,
    }
}

/// The database as it was before the upgrade whose migration is named `description`, and what
/// upgrades it.
async fn before_the_upgrade(db: &PgPool, description: &str) -> sqlx::migrate::Migrator {
    let migrator = sqlx::migrate!();
    let this = migrator
        .iter()
        .find(|m| &*m.description == description)
        .unwrap()
        .version;
    migrator.run_to(this - 1, db).await.unwrap();
    migrator
}

async fn role_with(db: &PgPool, name: &str, permissions: &[crate::roles::Permission]) -> Uuid {
    crate::roles::create(db, &crate::roles::Grant::command_line(), name, permissions)
        .await
        .unwrap()
}

/// Signed in with a role that has `permissions` and the customer access `access`.
async fn agent_with(
    db: &PgPool,
    email: &str,
    permissions: &[crate::roles::Permission],
    access: &CustomerAccess,
) -> Client {
    let role = role_with(db, &format!("Role of {email}"), permissions).await;
    Client::with_access(db, email, role, access).await
}

/// Runs `one` and `other` at the same moment, one waiting for the other: the row that `take` locks
/// by its `id`, which the first of them takes, is held until both wait for a lock, `one` before the
/// other when `one_first`. Returns the answers of `one` and of `other`.
async fn crossed(
    db: &PgPool,
    (take, id): (&'static str, Uuid),
    one_first: bool,
    one: impl Future<Output = (StatusCode, Value)>,
    other: impl Future<Output = (StatusCode, Value)>,
) -> ((StatusCode, Value), (StatusCode, Value)) {
    let mut holder = db.begin().await.unwrap();
    sqlx::query(take)
        .bind(id)
        .execute(&mut *holder)
        .await
        .unwrap();
    let after_the_first = async |second: bool| {
        if second {
            assert!(testing::some_statement_waits_for_a_lock(db).await);
        }
    };
    let one = async {
        after_the_first(!one_first).await;
        one.await
    };
    let other = async {
        after_the_first(one_first).await;
        other.await
    };
    let let_go = async {
        assert!(testing::statements_wait_for_locks(db, 2).await);
        holder.commit().await.unwrap();
    };
    let (one, other, ()) = tokio::join!(one, other, let_go);
    (one, other)
}

/// The id of the ticket with that number.
async fn ticket_id(db: &PgPool, number: i64) -> Uuid {
    sqlx::query_scalar("SELECT id FROM tickets WHERE number = $1")
        .bind(number)
        .fetch_one(db)
        .await
        .unwrap()
}

/// How a limited agent is refused an address nobody has outside the mail domains registered on the
/// customer, on every way of giving one: nothing in the answer depends on the address.
fn address_refused() -> (StatusCode, Value) {
    (
        StatusCode::FORBIDDEN,
        serde_json::json!({
            "error": "Only an agent with access to all customers can register an address outside \
                      the customer's mail domains.",
            "code": "address_outside_domains",
        }),
    )
}

/// Every request that changes something needs a permission: an agent whose role has none is
/// refused all of them. A new route without a check fails here.
#[sqlx::test]
async fn an_agent_without_permissions_changes_nothing(db: PgPool) {
    let reader = role_with(&db, "Reader", &[]).await;
    let api = Client::with_role(&db, "rita@northgate.test", reader).await;
    let customer = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, customer, None, "<one@brightfield.test>").await;
    let addon = crate::addons::register(&db, "assistant", "http://127.0.0.1:1", &[], &[])
        .await
        .unwrap();
    let proposal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO proposals (id, addon_id, ticket_id, kind, content)
         SELECT $1, $2, id, 'priority', '{\"kind\": \"priority\", \"priority\": \"high\"}'
         FROM tickets WHERE number = $3",
    )
    .bind(proposal)
    .bind(addon.id)
    .bind(number)
    .execute(&db)
    .await
    .unwrap();

    let spec = serde_json::to_value(super::openapi()).unwrap();
    let mut checked = 0;
    for (path, operations) in spec["paths"].as_object().unwrap() {
        // Signing in and out and one's own password are for everyone; add-ons use tokens; the
        // portal is requesters', and its own tests show that an agent's session opens none of it.
        if path.starts_with("/api/session")
            || path.starts_with("/api/addon/")
            || path.starts_with("/api/portal/")
        {
            continue;
        }
        for (method, operation) in operations.as_object().unwrap() {
            if method == "get" {
                continue;
            }
            let uri = path
                .replace("{number}", &number.to_string())
                .replace("{name}", "assistant")
                .replace("{domain}", "brightfield.test")
                .replace("{address}", "ada%40brightfield.test")
                .replace(
                    "{id}",
                    &if path.starts_with("/api/proposals/") {
                        proposal
                    } else {
                        Uuid::new_v4()
                    }
                    .to_string(),
                )
                .replace("{asset}", &Uuid::new_v4().to_string())
                .replace("{service}", &Uuid::new_v4().to_string())
                .replace("{customer}", &Uuid::new_v4().to_string());
            let body = operation
                .pointer("/requestBody/content/application~1json/schema")
                .map(|schema| sample(&spec, schema));
            let (status, json) = api.call(&method.to_uppercase(), &uri, body).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{} {uri} answered {status}: {json}",
                method.to_uppercase()
            );
            checked += 1;
        }
    }
    assert!(checked > 40, "only {checked} routes checked");

    for uri in [
        "/api/admin/agents",
        "/api/admin/roles",
        "/api/admin/addons",
        "/api/admin/addons/live-details-order",
        "/api/admin/mail",
        "/api/admin/identity-provider",
        "/api/figures-per-agent/record",
    ] {
        let (status, _) = api.call("GET", uri, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "GET {uri}");
    }
    // Reading stays open to every agent.
    api.get("/api/tickets").await;
    api.get("/api/asset-kinds").await;
    api.get("/api/topics").await;
    api.get(&format!("/api/tickets/{number}")).await;
    api.get("/api/inbox").await;
    api.get("/api/figures-per-agent").await;
    let me = api.get("/api/session").await;
    assert_eq!(me["role_name"], "Reader");
    assert_eq!(me["permissions"], serde_json::json!([]));
}

#[sqlx::test]
async fn a_role_allows_what_it_holds_and_changes_apply_at_once(db: PgPool) {
    use crate::roles::Permission;
    let sorter = role_with(&db, "Sorter", &[Permission::SortInbox]).await;
    let api = Client::with_role(&db, "sara@northgate.test", sorter).await;
    let message = testing::inbox_message(&db, "someone@elsewhere.test").await;
    let customer = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, customer, None, "<two@brightfield.test>").await;

    let (status, _) = api
        .call("POST", &format!("/api/inbox/{message}/discard"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let note = serde_json::json!({"body": "Called back."});
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/tickets/{number}/notes"),
            Some(note.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        json["error"],
        "Your role does not allow working on tickets."
    );

    crate::roles::update(
        &db,
        &crate::roles::Grant::command_line(),
        sorter,
        "Sorter",
        &[Permission::SortInbox, Permission::WorkTickets],
    )
    .await
    .unwrap();
    let (status, _) = api
        .call("POST", &format!("/api/tickets/{number}/notes"), Some(note))
        .await;
    assert!(status.is_success(), "{status}");

    // Taking a ticket is working on it; giving it to someone else is assigning.
    let me = serde_json::json!({"agent_id": api.agent});
    let (status, _) = api
        .call("PUT", &format!("/api/tickets/{number}/assignee"), Some(me))
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let admin = Client::new(&db).await;
    let other = serde_json::json!({"agent_id": admin.agent});
    let (status, _) = api
        .call(
            "PUT",
            &format!("/api/tickets/{number}/assignee"),
            Some(other),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test]
async fn administrators_manage_agents_through_the_api(db: PgPool) {
    let admin = Client::new(&db).await;
    let roles = admin.get("/api/admin/roles").await;
    let agent_role = roles
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["default"] == true)
        .unwrap()["id"]
        .clone();
    let (status, added) = admin
        .call(
            "POST",
            "/api/admin/agents",
            Some(serde_json::json!({"email": "Nina@Northgate.test", "name": "Nina", "role_id": agent_role})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    let password = added["password"].as_str().unwrap().to_owned();
    assert!(
        crate::auth::sign_in(
            &db,
            "nina@northgate.test",
            &password,
            crate::auth::tests::now()
        )
        .await
        .unwrap()
        .is_some()
    );
    let id = added["id"].as_str().unwrap();
    let (status, _) = admin
        .call("POST", &format!("/api/admin/agents/{id}/deactivate"), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let agents = admin.get("/api/admin/agents").await;
    assert!(
        agents
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["email"] == "nina@northgate.test" && a["deactivated_at"].is_string())
    );
    assert!(
        !admin
            .get("/api/agents")
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["email"] == "nina@northgate.test")
    );
    // The last Administrator cannot step down.
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{}/role", admin.agent),
            Some(serde_json::json!({"role_id": agent_role})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let mail = admin.get("/api/admin/mail").await;
    assert!(mail["reading"].is_null() && mail["outbox"]["waiting"] == 0);
}

/// An agent's name and e-mail are edited, unless the identity provider they are linked to
/// supplies them.
#[sqlx::test]
async fn a_linked_agents_name_and_email_are_not_edited_through_the_api(db: PgPool) {
    let admin = Client::new(&db).await;
    let cli = crate::roles::Grant::command_line();
    let bo = crate::agents::add(&db, &cli, "bo@example.com", "Bo", None, None)
        .await
        .unwrap()
        .id;
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{bo}"),
            Some(serde_json::json!({"email": "bo.lund@example.com", "name": "Bo Lund"})),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let agents = admin.get("/api/admin/agents").await;
    let listed = agents
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == bo.to_string());
    assert_eq!(listed.unwrap()["name"], "Bo Lund");

    sqlx::query(
        "INSERT INTO agent_identities (issuer, subject, agent_id)
         VALUES ('https://login.example.com/realms/staff', 'sub-bo', $1)",
    )
    .bind(bo)
    .execute(&db)
    .await
    .unwrap();
    let (status, json) = admin
        .call(
            "PUT",
            &format!("/api/admin/agents/{bo}"),
            Some(serde_json::json!({"email": "bo@example.com", "name": "Bo"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert_eq!(
        json["error"],
        "This agent signs in through the identity provider, which their name and e-mail come from."
    );
}

/// A requester with two addresses: either finds their tickets, the reply goes where they wrote
/// from, and the agent picks on a ticket they have not written on.
#[sqlx::test]
async fn a_requester_with_several_addresses_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let (status, json) = api
        .call(
            "POST",
            &format!("/api/requesters/{ada}/addresses"),
            Some(serde_json::json!({ "address": "Ada@Home.test" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let customer = api.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(
        customer["requester_list"][0]["addresses"],
        serde_json::json!(["ada@brightfield.test", "ada@home.test"])
    );

    let wrote = testing::ticket(&db, brightfield, Some(ada), "w@home.test").await;
    testing::message_from(&db, wrote, "ada@home.test").await;
    let silent = testing::ticket(&db, brightfield, Some(ada), "s@brightfield.test").await;

    let ticket = api.get(&format!("/api/tickets/{wrote}")).await;
    assert_eq!(ticket["requester"]["reply_to"], "ada@home.test");
    assert_eq!(ticket["requester"]["email"], "ada@home.test");
    let ticket = api.get(&format!("/api/tickets/{silent}")).await;
    assert!(ticket["requester"]["reply_to"].is_null());
    assert_eq!(ticket["requester"]["email"], "ada@brightfield.test");
    assert_eq!(
        numbers(&api.get("/api/tickets?q=home.test").await),
        [wrote, silent]
    );

    let reply = |n: i64, to: Option<&'static str>| {
        let api = &api;
        async move {
            api.call(
                "POST",
                &format!("/api/tickets/{n}/replies"),
                Some(serde_json::json!({ "body": "Restart it.", "to": to })),
            )
            .await
        }
    };
    let (status, _) = reply(wrote, Some("ada@brightfield.test")).await;
    assert_eq!(status, StatusCode::CONFLICT, "not where she wrote from");
    let (status, _) = reply(silent, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "the agent has to pick");
    assert_eq!(reply(wrote, None).await.0, StatusCode::ACCEPTED);
    assert_eq!(
        reply(silent, Some("ada@home.test")).await.0,
        StatusCode::ACCEPTED
    );
    let ticket = api.get(&format!("/api/tickets/{silent}")).await;
    assert_eq!(ticket["requester"]["last_picked"], "ada@home.test");
    assert!(ticket["requester"]["reply_to"].is_null());
    assert_eq!(
        ticket["requester"]["email"], "ada@home.test",
        "the ticket shows where its replies go"
    );
    let listed = api.get(&format!("/api/tickets?q=%23{silent}")).await;
    assert_eq!(listed[0]["requester_email"], "ada@home.test");
    let sent: Vec<(i64, String)> = sqlx::query_as(
        "SELECT t.number, m.to_address FROM messages m JOIN tickets t ON t.id = m.ticket_id
         WHERE m.direction = 'outbound' ORDER BY t.number",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        sent,
        [
            (wrote, "ada@home.test".to_owned()),
            (silent, "ada@home.test".to_owned())
        ]
    );

    // Add-ons find the requester's tickets by any of the addresses.
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &reader.token, api.agent);
    for address in ["ada@brightfield.test", "ADA@home.test"] {
        let found = bot
            .get(&format!("/api/addon/tickets?requester_email={address}"))
            .await;
        assert_eq!(numbers(&found), [wrote, silent], "{address}");
    }
    let seen = bot.get(&format!("/api/addon/tickets/{wrote}")).await;
    assert_eq!(
        seen["requester"]["addresses"],
        serde_json::json!(["ada@brightfield.test", "ada@home.test"])
    );

    let (status, _) = api
        .call(
            "DELETE",
            &format!("/api/requesters/{ada}/addresses/ada%40brightfield.test"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, json) = api
        .call(
            "DELETE",
            &format!("/api/requesters/{ada}/addresses/ada%40home.test"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
}

/// Sites are kept on the customer: added, corrected and retired, never deleted.
#[sqlx::test]
async fn sites_are_managed_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let (status, created) = api
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/sites"),
            Some(serde_json::json!({ "name": "Head office", "address": "Via dei Tigli 1, Valfiorita" })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let site = created["id"].as_str().unwrap().to_owned();

    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{brightfield}/sites"),
            Some(serde_json::json!({ "name": "head office", "address": "Corso dei Mulini 9" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");

    let (status, _) = api
        .call(
            "PUT",
            &format!("/api/sites/{site}"),
            Some(
                serde_json::json!({ "name": "Head office", "address": "Via dei Tigli 1A, Valfiorita" }),
            ),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = api
        .call("POST", &format!("/api/sites/{site}/retire"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    let customer = api.get(&format!("/api/customers/{brightfield}")).await;
    let sites = customer["sites"].as_array().unwrap();
    assert_eq!(sites.len(), 1);
    assert_eq!(sites[0]["address"], "Via dei Tigli 1A, Valfiorita");
    assert!(sites[0]["retired_at"].is_string());
    let (status, _) = api
        .call("DELETE", &format!("/api/sites/{site}"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::METHOD_NOT_ALLOWED,
        "sites are never deleted"
    );
}

/// A requester's page: details read and corrected, their site, and their tickets.
#[sqlx::test]
async fn a_requester_s_page_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
    let head = crate::sites::create(&db, brightfield, "Head office", "Via dei Tigli 1")
        .await
        .unwrap();
    let mine = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;
    testing::ticket(&db, brightfield, Some(lena), "l@brightfield.test").await;

    let (status, json) = api
        .call(
            "PUT",
            &format!("/api/requesters/{ada}"),
            Some(serde_json::json!({
                "name": "Ada Ferrini",
                "phone_numbers": ["000 000 0101"],
                "job_title": "Office manager",
                "notes": "Prefers phone calls.",
                "site_id": head,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let page = api.get(&format!("/api/requesters/{ada}")).await;
    assert_eq!(page["name"], "Ada Ferrini");
    assert_eq!(page["phone_numbers"], serde_json::json!(["000 000 0101"]));
    assert_eq!(page["site"]["name"], "Head office");
    assert_eq!(page["customer"]["name"], "Brightfield");
    assert_eq!(
        page["addresses"],
        serde_json::json!(["ada@brightfield.test"])
    );

    let tickets = api.get(&format!("/api/tickets?requester={ada}")).await;
    assert_eq!(numbers(&tickets), [mine]);
    let customer = api.get(&format!("/api/customers/{brightfield}")).await;
    let entry = customer["requester_list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == ada.to_string())
        .unwrap()
        .clone();
    assert_eq!(entry["site_id"], head.to_string());

    // Internal notes and the other details stay with the agents: add-ons never see them.
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into(), "directory:read".into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &reader.token, api.agent);
    let seen = bot
        .get(&format!("/api/addon/tickets/{mine}"))
        .await
        .to_string();
    for private in [
        "Prefers phone calls",
        "000 000 0101",
        "Office manager",
        "Head office",
    ] {
        assert!(
            !seen.contains(private),
            "an add-on sees {private:?}: {seen}"
        );
    }

    let (status, _) = api
        .call("GET", &format!("/api/requesters/{}", Uuid::new_v4()), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A customer's details corrected and cleared on its page, and an offboarded customer that comes
/// back and is offered again for new tickets.
#[sqlx::test]
async fn a_customer_s_page_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let page = format!("/api/customers/{brightfield}");

    let (status, json) = api
        .call(
            "PUT",
            &page,
            Some(serde_json::json!({
                "name": "Brightfield",
                "legal_name": "Brightfield Labs S.r.l.",
                "tax_id": "00000000000",
                "tax_country": "it",
                "address": "Via dei Tigli 1\nValfiorita",
                "phone": "000 000 0100",
                "website": "https://brightfield.test",
                "notes": "Billing goes through Lena.",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let shown = api.get(&page).await;
    assert_eq!(shown["legal_name"], "Brightfield Labs S.r.l.");
    assert_eq!(shown["tax_country"], "IT");
    assert_eq!(shown["website"], "https://brightfield.test");
    assert_eq!(shown["notes"], "Billing goes through Lena.");

    // A detail left out is cleared; a tax identifier alone is refused.
    let (status, json) = api
        .call(
            "PUT",
            &page,
            Some(serde_json::json!({ "name": "Brightfield", "tax_id": "00000000000" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let (status, _) = api
        .call(
            "PUT",
            &page,
            Some(serde_json::json!({ "name": "Brightfield" })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let shown = api.get(&page).await;
    assert!(
        shown["legal_name"].is_null() && shown["tax_id"].is_null(),
        "{shown}"
    );
    assert_eq!(shown["notes"], "");

    let offered = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == brightfield.to_string())
    };
    let (status, _) = api.call("POST", &format!("{page}/offboard"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!offered(&api.get("/api/customers").await));
    let (status, json) = api
        .call("PUT", &page, Some(serde_json::json!({ "name": "X" })))
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "an offboarded customer does not change: {json}"
    );

    let (status, json) = api.call("POST", &format!("{page}/bring-back"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert!(offered(&api.get("/api/customers").await));
    assert!(api.get(&page).await["offboarded_at"].is_null());
    let (status, _) = api.call("POST", &format!("{page}/bring-back"), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "it is no longer offboarded");
}

/// A requester is marked departed and brought back from their page, and is shown as departed
/// wherever they appear.
#[sqlx::test]
async fn a_requester_departs_and_comes_back_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let api = Client::new(&db).await;
    let worker = role_with(&db, "Ticket worker", &[Permission::WorkTickets]).await;
    let worker = Client::with_role(&db, "wanda@northgate.test", worker).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let n = testing::ticket(&db, brightfield, Some(ada), "a@brightfield.test").await;

    let depart = format!("/api/requesters/{ada}/depart");
    let (status, _) = worker.call("POST", &depart, None).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "departing needs managing customers"
    );
    let (status, json) = api.call("POST", &depart, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, _) = api.call("POST", &depart, None).await;
    assert_eq!(status, StatusCode::CONFLICT, "departed twice");

    let page = api.get(&format!("/api/requesters/{ada}")).await;
    assert!(page["departed_at"].is_string(), "{page}");
    let customer = api.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(customer["requester_list"][0]["departed"], true);
    let ticket = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(ticket["requester"]["departed"], true);
    let list = api.get("/api/tickets").await;
    assert_eq!(list[0]["requester_departed"], true);
    // Their message waits in the inbox, which says why.
    testing::inbox_message(&db, "ada@brightfield.test").await;
    testing::inbox_message(&db, "someone@elsewhere.test").await;
    let inbox = api.get("/api/inbox").await;
    assert_eq!(inbox[0]["departed_from"], "Brightfield", "{inbox}");
    assert!(inbox[1]["departed_from"].is_null(), "{inbox}");

    let (status, json) = api
        .call(
            "POST",
            "/api/tickets",
            Some(serde_json::json!({
                "customer_id": brightfield,
                "title": "Phone: VPN down",
                "requester_email": "ada@brightfield.test",
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");

    let back = format!("/api/requesters/{ada}/bring-back");
    let (status, _) = worker.call("POST", &back, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, json) = api.call("POST", &back, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let page = api.get(&format!("/api/requesters/{ada}")).await;
    assert!(page["departed_at"].is_null());
    let ticket = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(ticket["requester"]["departed"], false);
}

/// External references are listed on the customer's page, added and removed by those who manage
/// customers; a name already naming another customer in the same system is refused.
#[sqlx::test]
async fn external_references_are_managed_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let add = |customer: Uuid, system: &str, name: &str| {
        (
            format!("/api/customers/{customer}/external-references"),
            serde_json::json!({ "system": system, "name": name }),
        )
    };

    let (uri, body) = add(brightfield, "Watchtower", "Brightfield/Offices");
    let (status, created) = api.call("POST", &uri, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let offices = created["id"].as_str().unwrap().to_owned();
    let (uri, body) = add(brightfield, "Watchtower", "Brightfield/Lab");
    let (status, _) = api.call("POST", &uri, Some(body)).await;
    assert_eq!(status, StatusCode::CREATED);

    let (uri, body) = add(harbor, "watchtower", "brightfield/offices");
    let (status, refused) = api.call("POST", &uri, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(
        refused["error"].as_str().unwrap().contains("Brightfield"),
        "{refused}"
    );

    let page = api.get(&format!("/api/customers/{brightfield}")).await;
    let listed: Vec<(&str, &str)> = page["external_references"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["system"].as_str().unwrap(), r["name"].as_str().unwrap()))
        .collect();
    assert_eq!(
        listed,
        [
            ("Watchtower", "Brightfield/Lab"),
            ("Watchtower", "Brightfield/Offices")
        ]
    );

    // Changing them needs managing customers.
    let reader = role_with(&db, "Reader", &[Permission::WorkTickets]).await;
    let rita = Client::with_role(&db, "rita@northgate.test", reader).await;
    let (uri, body) = add(harbor, "Watchtower", "Harbor");
    let (status, _) = rita.call("POST", &uri, Some(body)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let remove_offices = format!("/api/external-references/{offices}");
    let (status, _) = rita.call("DELETE", &remove_offices, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let remove = || api.call("DELETE", &remove_offices, None);
    let (status, _) = remove().await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let page = api.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(page["external_references"].as_array().unwrap().len(), 1);
    let (status, _) = remove().await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (uri, body) = add(harbor, "Watchtower", "Brightfield/Offices");
    let (status, _) = api.call("POST", &uri, Some(body)).await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "the removed name is free again"
    );
}

/// The System field offers the systems in use across all customers, one spelling each.
#[sqlx::test]
async fn the_systems_in_use_are_offered_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    crate::external_references::add(
        &db,
        brightfield,
        "Watchtower",
        "Brightfield/Offices",
        &CustomerAccess::All,
    )
    .await
    .unwrap();
    crate::external_references::add(&db, harbor, "WATCHTOWER", "Harbor", &CustomerAccess::All)
        .await
        .unwrap();
    crate::external_references::add(&db, harbor, "Ledgerly", "HRB-0007", &CustomerAccess::All)
        .await
        .unwrap();

    let systems = api.get("/api/external-references/systems").await;
    assert_eq!(systems, serde_json::json!(["Ledgerly", "Watchtower"]));
}

/// An offboarded customer's external references do not change: adding and removing are refused.
#[sqlx::test]
async fn an_offboarded_customer_s_external_references_are_refused_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let harbor = crate::customers::create(&db, "Harbor Lane", &[])
        .await
        .unwrap();
    let reference =
        crate::external_references::add(&db, harbor, "Watchtower", "Harbor", &CustomerAccess::All)
            .await
            .unwrap();
    crate::customers::offboard(&db, harbor).await.unwrap();

    let (status, json) = api
        .call(
            "POST",
            &format!("/api/customers/{harbor}/external-references"),
            Some(serde_json::json!({ "system": "Watchtower", "name": "Harbor/Docks" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let (status, json) = api
        .call(
            "DELETE",
            &format!("/api/external-references/{reference}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let page = api.get(&format!("/api/customers/{harbor}")).await;
    assert_eq!(page["external_references"].as_array().unwrap().len(), 1);
}

/// Add-ons with `directory:read` read the external references of the customers they see, so that
/// they tell which customer a name of their own system belongs to.
#[sqlx::test]
async fn an_addon_reads_the_external_references_of_the_customers_it_sees(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = crate::customers::create(&db, "Harbor Lane", &[])
        .await
        .unwrap();
    crate::external_references::add(
        &db,
        brightfield,
        "Watchtower",
        "Brightfield/Offices",
        &CustomerAccess::All,
    )
    .await
    .unwrap();
    crate::external_references::add(&db, harbor, "Watchtower", "Harbor", &CustomerAccess::All)
        .await
        .unwrap();
    crate::customers::offboard(&db, harbor).await.unwrap();

    let directory = crate::addons::register(
        &db,
        "watchtower",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::DIRECTORY_READ.into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &directory.token, api.agent);
    let customers = bot.get("/api/addon/customers").await;
    let customers = customers.as_array().unwrap();
    assert_eq!(customers.len(), 1, "offboarded customers are not seen");
    assert_eq!(customers[0]["name"], "Brightfield");
    assert_eq!(
        customers[0]["external_references"],
        serde_json::json!([{ "system": "Watchtower", "name": "Brightfield/Offices" }])
    );

    let blind = crate::addons::register(
        &db,
        "blind",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::TICKETS_READ.into()],
    )
    .await
    .unwrap();
    let (status, _) = Client::new_with_token(&db, &blind.token, api.agent)
        .call("GET", "/api/addon/customers", None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "directory:read is needed");
}

/// Two requesters of one customer are merged from the page of the one that remains, by agents who
/// manage customers; requesters of different customers are refused.
#[sqlx::test]
async fn requesters_are_merged_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let api = Client::new(&db).await;
    let mover = role_with(&db, "Mover", &[Permission::MoveTickets]).await;
    let mover = Client::with_role(&db, "mina@northgate.test", mover).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let twin = testing::requester(&db, brightfield, "a.ferrini@home.test").await;
    let ivo = testing::requester(&db, harbor, "ivo@harbor.test").await;
    let n = testing::ticket(&db, brightfield, Some(twin), "t1@home.test").await;

    let merge = format!("/api/requesters/{ada}/merge");
    let (status, _) = mover
        .call(
            "POST",
            &merge,
            Some(serde_json::json!({ "requester_id": twin })),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "merging needs managing customers"
    );
    let (status, json) = api
        .call(
            "POST",
            &merge,
            Some(serde_json::json!({ "requester_id": ivo })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    let (status, json) = api
        .call(
            "POST",
            &merge,
            Some(serde_json::json!({ "requester_id": twin })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let page = api.get(&format!("/api/requesters/{ada}")).await;
    assert_eq!(
        page["addresses"],
        serde_json::json!(["ada@brightfield.test", "a.ferrini@home.test"])
    );
    let (status, _) = api
        .call("GET", &format!("/api/requesters/{twin}"), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let ticket = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(ticket["requester"]["id"], ada.to_string());
    let customer = api.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(customer["requester_list"].as_array().unwrap().len(), 1);
}

/// A requester is moved from their page with all their tickets, by agents who move tickets to
/// another customer; the page first shows what the move unlinks.
#[sqlx::test]
async fn a_requester_is_moved_from_their_page_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let manager = role_with(&db, "Manager", &[Permission::ManageCustomers]).await;
    let manager = Client::with_role(&db, "mara@northgate.test", manager).await;
    let mover = role_with(&db, "Mover", &[Permission::MoveTickets]).await;
    let mover = Client::with_role(&db, "mina@northgate.test", mover).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    let first = testing::ticket(&db, brightfield, Some(ada), "a1@brightfield.test").await;
    let second = testing::ticket(&db, brightfield, Some(ada), "a2@brightfield.test").await;
    let laptop = testing::asset(&db, brightfield, "Laptop", "BF-LT-07").await;
    crate::catalog::link_asset(&db, second, laptop, true)
        .await
        .unwrap();

    let preview = manager
        .get(&format!(
            "/api/requesters/{ada}/move-preview?customer_id={harbor}"
        ))
        .await;
    assert_eq!(preview["tickets"], 2);
    assert_eq!(preview["assets"][0]["name"], "BF-LT-07");
    assert_eq!(preview["services"], serde_json::json!([]));

    let moving = format!("/api/requesters/{ada}/move");
    let to_harbor = serde_json::json!({ "customer_id": harbor });
    let (status, _) = manager.call("POST", &moving, Some(to_harbor.clone())).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "moving needs moving tickets to another customer"
    );
    let (status, json) = mover.call("POST", &moving, Some(to_harbor.clone())).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    assert_eq!(json, serde_json::json!({ "moved": 2, "unlinked": 1 }));
    for n in [first, second] {
        let ticket = mover.get(&format!("/api/tickets/{n}")).await;
        assert_eq!(ticket["customer"]["id"], harbor.to_string());
    }
    let (status, json) = mover.call("POST", &moving, Some(to_harbor)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
}

/// Key requesters are marked, given another contact address and unmarked on the customer's page by
/// agents who manage customers; a departed requester is not marked. A reply on a ticket without a
/// requester, by an agent who replies to requesters, goes to each key requester, and is refused
/// when the customer has none.
#[sqlx::test]
async fn key_requesters_are_marked_and_written_to_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let manager = role_with(&db, "Manager", &[Permission::ManageCustomers]).await;
    let manager = Client::with_role(&db, "mara@northgate.test", manager).await;
    let replier = role_with(&db, "Replier", &[Permission::Reply]).await;
    let replier = Client::with_role(&db, "remo@northgate.test", replier).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    crate::requesters::add_address(&db, ada, "ada@home.test", &CustomerAccess::All)
        .await
        .unwrap();
    let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
    let gone = testing::requester(&db, brightfield, "rino@brightfield.test").await;
    crate::requesters::depart(&db, gone).await.unwrap();
    let n = testing::ticket(&db, brightfield, None, "alert@monitor.test").await;
    let other = testing::ticket(&db, harbor, None, "alert2@monitor.test").await;
    let key = |id: Uuid| format!("/api/requesters/{id}/key");
    let at = |address: &str| Some(serde_json::json!({ "contact_address": address }));

    let (status, _) = replier.call("PUT", &key(ada), at("ada@home.test")).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "marking needs managing customers"
    );
    for (id, address) in [
        (ada, "ada@brightfield.test"),
        (lena, "lena@brightfield.test"),
    ] {
        let (status, json) = manager.call("PUT", &key(id), at(address)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    }
    let (status, json) = manager.call("PUT", &key(ada), at("ada@home.test")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, json) = manager
        .call("PUT", &key(gone), at("rino@brightfield.test"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "a departed requester: {json}");
    let (status, _) = replier.call("DELETE", &key(lena), None).await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "unmarking needs managing customers"
    );
    let (status, json) = manager.call("DELETE", &key(lena), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");

    let page = manager.get(&format!("/api/customers/{brightfield}")).await;
    let contacts: Vec<(String, Value)> = page["requester_list"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["id"].as_str().unwrap().to_owned(),
                r["contact_address"].clone(),
            )
        })
        .collect();
    assert_eq!(
        contacts,
        [
            (ada.to_string(), Value::from("ada@home.test")),
            (lena.to_string(), Value::Null),
            (gone.to_string(), Value::Null)
        ]
    );

    let ticket = replier.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(
        ticket["key_requesters"][0]["contact_address"],
        "ada@home.test"
    );
    let reply = Some(serde_json::json!({ "body": "We are on it." }));
    let (status, json) = replier
        .call("POST", &format!("/api/tickets/{n}/replies"), reply.clone())
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{json}");
    let ticket = replier.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(ticket["requester"], Value::Null);
    let to: Vec<&Value> = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["direction"] == "outbound")
        .map(|e| &e["to_address"])
        .collect();
    assert_eq!(to, [&Value::from("ada@home.test")]);
    let (status, json) = replier
        .call("POST", &format!("/api/tickets/{other}/replies"), reply)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "nobody to reply to: {json}");
}

/// A key requester who stops being one while a reply to them is being queued is a change the agent
/// reloads for, and the refusal names their address as written.
#[sqlx::test]
async fn a_reply_to_one_who_just_stopped_being_a_key_requester_names_their_address(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    crate::key_requesters::mark(&db, ada, None).await.unwrap();
    let n = testing::ticket(&db, brightfield, None, "alert@monitor.test").await;
    // Ada stops being a key requester after the core has read the key requesters, just before
    // the message to her is written.
    sqlx::raw_sql(
        "CREATE FUNCTION unmark_before_writing() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN
             DELETE FROM key_requesters WHERE contact_address = NEW.to_address;
             RETURN NEW;
         END;
         $$;
         CREATE TRIGGER unmark_before_writing BEFORE INSERT ON messages
             FOR EACH ROW EXECUTE FUNCTION unmark_before_writing();",
    )
    .execute(&db)
    .await
    .unwrap();

    let (status, json) = api
        .call(
            "POST",
            &format!("/api/tickets/{n}/replies"),
            Some(serde_json::json!({ "body": "We are on it." })),
        )
        .await;
    assert_eq!(
        (status, &json["error"]),
        (
            StatusCode::CONFLICT,
            &Value::from(
                "The address ada@brightfield.test no longer belongs to the ticket's requester or \
                 a key requester of its customer; reload and try again."
            )
        )
    );
}

/// Add-ons read a ticket without its customer's key requesters and their contact addresses: no
/// add-on needs them.
#[sqlx::test]
async fn add_ons_do_not_read_key_requesters(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let lena = testing::requester(&db, brightfield, "lena@brightfield.test").await;
    crate::key_requesters::mark(&db, lena, None).await.unwrap();
    let n = testing::ticket(&db, brightfield, None, "alert@monitor.test").await;
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &reader.token, api.agent);

    let seen = bot.get(&format!("/api/addon/tickets/{n}")).await;
    assert_eq!(seen["number"], n);
    assert!(seen.get("key_requesters").is_none(), "{seen}");
    assert!(
        !seen.to_string().contains("lena@brightfield.test"),
        "{seen}"
    );
    let agents = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(
        agents["key_requesters"][0]["contact_address"],
        "lena@brightfield.test"
    );
}

/// An add-on with `tickets:write` opens a ticket and adds notes, which agents see as the
/// add-on's; without the scope both are refused with the sentence the other calls give.
#[sqlx::test]
async fn an_addon_opens_tickets_and_adds_notes_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let harbor = testing::customer(&db, "Harbor Lane").await;
    let server = testing::asset(&db, brightfield, "Server", "SRV-01").await;
    let theirs = testing::asset(&db, harbor, "Server", "HL-SRV-07").await;
    let backup = crate::catalog::create_service(&db, "Backup", "")
        .await
        .unwrap();
    crate::catalog::use_service(&db, backup, brightfield)
        .await
        .unwrap();
    let watchtower = crate::addons::register(
        &db,
        "watchtower",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::TICKETS_WRITE.into()],
    )
    .await
    .unwrap();
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::TICKETS_READ.into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &watchtower.token, api.agent);
    let reader_bot = Client::new_with_token(&db, &reader.token, api.agent);
    let ticket = serde_json::json!({
        "customer_id": brightfield,
        "title": "SRV-01: backup failed",
        "description": "The nightly job ended with error 4.",
        "priority": "urgent",
        "asset_ids": [server],
        "service_ids": [backup],
    });

    let (status, refused) = reader_bot
        .call("POST", "/api/addon/tickets", Some(ticket.clone()))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The add-on reader lacks the scope tickets:write."
    );
    let mut wrong = ticket.clone();
    wrong["asset_ids"] = serde_json::json!([server, theirs]);
    let (status, refused) = bot.call("POST", "/api/addon/tickets", Some(wrong)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The asset HL-SRV-07 belongs to another customer than Brightfield."
    );

    let (status, opened) = bot.call("POST", "/api/addon/tickets", Some(ticket)).await;
    assert_eq!(status, StatusCode::CREATED, "{opened}");
    let n = opened["number"].as_i64().unwrap();
    let note = serde_json::json!({"body": "The rerun succeeded."});
    let (status, refused) = reader_bot
        .call(
            "POST",
            &format!("/api/addon/tickets/{n}/notes"),
            Some(note.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The add-on reader lacks the scope tickets:write."
    );
    let (status, _) = bot
        .call("POST", &format!("/api/addon/tickets/{n}/notes"), Some(note))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = bot
        .call(
            "POST",
            "/api/addon/tickets/9999/notes",
            Some(serde_json::json!({"body": "Hello."})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let seen = api.get(&format!("/api/tickets/{n}")).await;
    assert_eq!(seen["opened_by_addon"], "watchtower");
    assert_eq!(seen["requester"], Value::Null);
    assert_eq!(seen["priority"], "urgent");
    assert_eq!(seen["assets"][0]["name"], "SRV-01");
    assert_eq!(seen["services"][0]["name"], "Backup");
    let notes: Vec<(&str, bool, &str)> = seen["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            assert_eq!(e["kind"], "note", "{e}");
            (
                e["author_name"].as_str().unwrap(),
                e["by_addon"].as_bool().unwrap(),
                e["body"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        notes,
        [
            ("watchtower", true, "The nightly job ended with error 4."),
            ("watchtower", true, "The rerun succeeded."),
        ]
    );
    // Add-ons reading the ticket see which add-on opened it, but not its notes.
    let read = reader_bot.get(&format!("/api/addon/tickets/{n}")).await;
    assert_eq!(read["opened_by_addon"], "watchtower");
    assert_eq!(read["timeline"], serde_json::json!([]));
    let by_hand = testing::ticket(&db, brightfield, None, "h1@brightfield.test").await;
    let by_hand = api.get(&format!("/api/tickets/{by_hand}")).await;
    assert_eq!(by_hand["opened_by_addon"], Value::Null);
}

/// An add-on resolves the tickets it opened, after reading whether an agent has worked on them,
/// without their notes; the change names the add-on. Without `tickets:write` it is refused with
/// the scope error, and so is a ticket it did not open.
#[sqlx::test]
async fn an_addon_resolves_the_tickets_it_opened_through_the_api(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let watchtower = crate::addons::register(
        &db,
        "watchtower",
        "http://127.0.0.1:9",
        &[],
        &[
            crate::addons::TICKETS_READ.into(),
            crate::addons::TICKETS_WRITE.into(),
        ],
    )
    .await
    .unwrap();
    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::TICKETS_READ.into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &watchtower.token, api.agent);
    let reader_bot = Client::new_with_token(&db, &reader.token, api.agent);
    let opened = |title: &'static str| {
        let bot = &bot;
        async move {
            let (status, opened) = bot
                .call(
                    "POST",
                    "/api/addon/tickets",
                    Some(
                        serde_json::json!({"customer_id": brightfield, "title": title,
                        "description": "Seen at 03:10."}),
                    ),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{opened}");
            opened["number"].as_i64().unwrap()
        }
    };
    let quiet = opened("SRV-01: disk full").await;
    let busy = opened("SRV-02: disk full").await;
    let (status, _) = api
        .call(
            "POST",
            &format!("/api/tickets/{busy}/notes"),
            Some(serde_json::json!({"body": "Looking into it."})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);

    let read = bot.get(&format!("/api/addon/tickets/{quiet}")).await;
    assert_eq!(read["worked_on_by_agent"], false, "only its own note");
    let read = bot.get(&format!("/api/addon/tickets/{busy}")).await;
    assert_eq!(read["worked_on_by_agent"], true, "an agent's note");
    assert_eq!(read["timeline"], serde_json::json!([]), "no notes given");

    let resolve = |n: i64| format!("/api/addon/tickets/{n}/resolve");
    let (status, refused) = reader_bot.call("POST", &resolve(quiet), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        "The add-on reader lacks the scope tickets:write."
    );
    let by_hand = testing::ticket(&db, brightfield, None, "h1@brightfield.test").await;
    let (status, refused) = bot.call("POST", &resolve(by_hand), None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        refused["error"],
        format!(
            "The add-on watchtower did not open the ticket #{by_hand}: an add-on resolves only \
             the tickets it opened."
        )
    );
    let (status, _) = bot.call("POST", &resolve(9999), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(testing::state_changes(&db).await.is_empty());

    let (status, json) = bot.call("POST", &resolve(quiet), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    let (status, _) = bot.call("POST", &resolve(quiet), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "already resolved");
    assert_eq!(
        api.get(&format!("/api/tickets/{quiet}")).await["state"],
        "resolved"
    );
    assert_eq!(
        testing::state_changes(&db).await,
        [
            serde_json::json!({"ticket_number": quiet, "old_state": "open",
            "new_state": "resolved", "changed_by": {"kind": "addon", "addon": "watchtower"}})
        ]
    );
}

/// The specification describes the ticket an add-on opens with its own fields, not those of the
/// ticket an agent opens by hand.
#[test]
fn the_specification_describes_the_ticket_an_addon_opens() {
    let spec = serde_json::to_value(super::openapi()).unwrap();
    let body = &spec["paths"]["/api/addon/tickets"]["post"]["requestBody"]["content"]["application/json"]
        ["schema"]["$ref"];
    let name = body.as_str().unwrap().rsplit('/').next().unwrap();
    let mut fields: Vec<&str> = spec["components"]["schemas"][name]["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    fields.sort();
    assert_eq!(
        fields,
        [
            "asset_ids",
            "customer_id",
            "description",
            "priority",
            "reference",
            "service_ids",
            "title"
        ]
    );
}

/// The specification describes `ticket.state_changed` as a webhook: the envelope the core posts,
/// with the ticket, the two states, who changed it and what it waits for.
#[test]
fn the_specification_describes_the_event_ticket_state_changed() {
    let spec = serde_json::to_value(super::openapi()).unwrap();
    let schema = |reference: &Value| {
        let name = reference.as_str().unwrap().rsplit('/').next().unwrap();
        let properties = &spec["components"]["schemas"][name]["properties"];
        let mut fields: Vec<String> = properties.as_object().unwrap().keys().cloned().collect();
        fields.sort();
        (properties.clone(), fields)
    };
    let body = &spec["webhooks"]["ticket.state_changed"]["post"]["requestBody"]["content"]["application/json"]
        ["schema"]["$ref"];
    let (envelope, fields) = schema(body);
    assert_eq!(fields, ["created_at", "data", "id", "kind"]);
    let (_, fields) = schema(&envelope["data"]["$ref"]);
    assert_eq!(
        fields,
        [
            "agreed_date",
            "changed_by",
            "new_state",
            "old_state",
            "reference",
            "ticket_number",
            "waiting_reason"
        ]
    );
}

/// An add-on's token, whatever its scopes, opens no agent's call: it cannot reply, assign or
/// change anything else on a ticket. Among the add-on's own calls, only these change something;
/// a new one fails here until it is added.
#[sqlx::test]
async fn an_addon_s_token_changes_nothing_but_its_own_calls(db: PgPool) {
    let api = Client::new(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let number = testing::ticket(&db, brightfield, None, "<one@brightfield.test>").await;
    let scopes: Vec<String> = crate::addons::SCOPES
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let everything = crate::addons::register(&db, "watchtower", "http://127.0.0.1:9", &[], &scopes)
        .await
        .unwrap();
    let bot = Client::new_with_token(&db, &everything.token, api.agent);

    let spec = serde_json::to_value(super::openapi()).unwrap();
    let mut addon_writes = Vec::new();
    let mut checked = 0;
    for (path, operations) in spec["paths"].as_object().unwrap() {
        for (method, operation) in operations.as_object().unwrap() {
            if method == "get" {
                continue;
            }
            if path.starts_with("/api/addon/") {
                addon_writes.push(format!("{} {path}", method.to_uppercase()));
                continue;
            }
            // Signing in and out are open to anyone and need no session; the portal is
            // requesters', with a session cookie of its own, and an add-on's token is none.
            if path == "/api/session" || path.starts_with("/api/portal/") {
                continue;
            }
            let uri = path
                .replace("{number}", &number.to_string())
                .replace("{name}", "watchtower")
                .replace("{domain}", "brightfield.test")
                .replace("{address}", "ada%40brightfield.test")
                .replace("{id}", &Uuid::new_v4().to_string())
                .replace("{asset}", &Uuid::new_v4().to_string())
                .replace("{service}", &Uuid::new_v4().to_string())
                .replace("{customer}", &Uuid::new_v4().to_string());
            let body = operation
                .pointer("/requestBody/content/application~1json/schema")
                .map(|schema| sample(&spec, schema));
            let (status, json) = bot.call(&method.to_uppercase(), &uri, body).await;
            assert_eq!(
                status,
                StatusCode::UNAUTHORIZED,
                "{} {uri} answered {status}: {json}",
                method.to_uppercase()
            );
            checked += 1;
        }
    }
    assert!(checked > 40, "only {checked} routes checked");
    addon_writes.sort();
    assert_eq!(
        addon_writes,
        [
            "POST /api/addon/assets",
            "POST /api/addon/assets/{id}/retire",
            "POST /api/addon/assets/{id}/unlink",
            "POST /api/addon/proposals",
            "POST /api/addon/remote-sessions/end",
            "POST /api/addon/tickets",
            "POST /api/addon/tickets/{number}/notes",
            "POST /api/addon/tickets/{number}/resolve",
            "PUT /api/addon/assets/{id}",
            "PUT /api/addon/conflicts",
            "PUT /api/addon/display-name",
            "PUT /api/addon/names",
        ]
    );
    let ticket = api.get(&format!("/api/tickets/{number}")).await;
    assert_eq!(ticket["state"], "open");
    assert_eq!(ticket["assignee"], Value::Null);
    assert_eq!(ticket["timeline"].as_array().unwrap().len(), 1);
}

#[sqlx::test]
async fn an_import_is_previewed_then_applied(db: PgPool) {
    let api = Client::new(&db).await;
    let import = serde_json::json!({ "files": [
        { "kind": "sites", "content": "customer;name;address\r\nBrightfield;Head office;Via dei Tigli 1\r\nNowhere;Lab;Via del Glicine 3\r\n" },
        { "kind": "customers", "content": "\u{feff}name,tax_id,tax_country\nBrightfield,,\nHarbor Lane,000,ITA\n" },
    ]});

    let (status, preview) = api
        .call("POST", "/api/imports/preview", Some(import.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["files"][0]["kind"], "customers");
    assert_eq!(preview["files"][0]["rows"][0]["outcome"], "create");
    assert_eq!(preview["files"][0]["rows"][1]["outcome"], "left_out");
    assert_eq!(preview["files"][1]["rows"][1]["line"], 3);
    assert!(
        preview["files"][1]["left_out"]
            .as_str()
            .unwrap()
            .starts_with("customer;name;address;error\r\nNowhere;Lab;"),
        "{preview}"
    );
    assert_eq!(api.get("/api/customers/all").await, serde_json::json!([]));

    let (status, applied) = api.call("POST", "/api/imports", Some(import)).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["applied"], true);
    let customers = api.get("/api/customers/all").await;
    assert_eq!(customers[0]["name"], "Brightfield");
    let brightfield = customers[0]["id"].as_str().unwrap();
    let shown = api.get(&format!("/api/customers/{brightfield}")).await;
    assert_eq!(shown["sites"][0]["name"], "Head office");
}

#[sqlx::test]
async fn requesters_are_imported_after_their_customers_and_sites(db: PgPool) {
    let api = Client::new(&db).await;
    let import = serde_json::json!({ "files": [
        { "kind": "requesters", "content": "customer,email_addresses,name,site\n\
            Brightfield,ada@brightfield.test,Ada Ferrini,Head office\n\
            Brightfield,ada@brightfield.test,Ada F.,\n" },
        { "kind": "sites", "content": "customer,name,address\nBrightfield,Head office,Via dei Tigli 1\n" },
        { "kind": "customers", "content": "name\nBrightfield\n" },
    ]});
    let (status, preview) = api
        .call("POST", "/api/imports/preview", Some(import.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["files"][2]["kind"], "requesters");
    assert_eq!(preview["files"][2]["rows"][0]["outcome"], "create");
    assert_eq!(
        preview["files"][2]["rows"][0]["label"],
        "Brightfield / Ada Ferrini (ada@brightfield.test)"
    );
    assert_eq!(preview["files"][2]["rows"][1]["outcome"], "left_out");
    assert!(
        preview["files"][2]["left_out"]
            .as_str()
            .unwrap()
            .starts_with("customer,email_addresses,name,site,error\r\nBrightfield,ada@brightfield.test,Ada F.,,line 2 already imports"),
        "{preview}"
    );

    let (status, applied) = api.call("POST", "/api/imports", Some(import)).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let customers = api.get("/api/customers/all").await;
    let brightfield = customers[0]["id"].as_str().unwrap();
    let shown = api.get(&format!("/api/customers/{brightfield}")).await;
    let ada = shown["requester_list"][0]["id"].as_str().unwrap();
    let ada = api.get(&format!("/api/requesters/{ada}")).await;
    assert_eq!(ada["name"], "Ada Ferrini");
    assert_eq!(ada["site"]["name"], "Head office");
}

/// Assets are imported last, by an agent who manages customers and the catalog; an import with
/// an assets file is refused as a whole to an agent who manages customers only.
#[sqlx::test]
async fn assets_are_imported_by_an_agent_who_manages_the_catalog_too(db: PgPool) {
    use crate::roles::Permission;
    testing::asset_kind(&db, "Laptop").await;
    let import = serde_json::json!({ "files": [
        { "kind": "assets", "content": "customer,name,serial_number,kind,site\n\
            Brightfield,PC-0042,SN-0042,laptop,Head office\n\
            Brightfield,PC-0043,,Tablet,\n" },
        { "kind": "sites", "content": "customer,name,address\nBrightfield,Head office,Via dei Tigli 1\n" },
        { "kind": "customers", "content": "name\nBrightfield\n" },
    ]});
    let customers_only = role_with(&db, "Accounts", &[Permission::ManageCustomers]).await;
    let customers_only = Client::with_role(&db, "carla@northgate.test", customers_only).await;
    for uri in ["/api/imports/preview", "/api/imports"] {
        let (status, json) = customers_only.call("POST", uri, Some(import.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {json}");
    }
    assert_eq!(
        customers_only.get("/api/customers/all").await,
        serde_json::json!([])
    );

    let both = role_with(
        &db,
        "Inventory",
        &[Permission::ManageCustomers, Permission::ManageCatalog],
    )
    .await;
    let api = Client::with_role(&db, "ivo@northgate.test", both).await;
    let (status, preview) = api
        .call("POST", "/api/imports/preview", Some(import.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["files"][2]["kind"], "assets");
    assert_eq!(preview["files"][2]["rows"][0]["outcome"], "create");
    assert_eq!(
        preview["files"][2]["rows"][0]["label"],
        "Brightfield / PC-0042 (SN-0042)"
    );
    assert!(
        preview["files"][2]["left_out"]
            .as_str()
            .unwrap()
            .starts_with(
                "customer,name,serial_number,kind,site,error\r\nBrightfield,PC-0043,,Tablet,,there is no asset kind called Tablet"
            ),
        "{preview}"
    );

    let (status, applied) = api.call("POST", "/api/imports", Some(import)).await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let customers = api.get("/api/customers/all").await;
    let brightfield = customers[0]["id"].as_str().unwrap();
    let assets = api
        .get(&format!("/api/customers/{brightfield}/assets"))
        .await;
    assert_eq!(assets.as_array().unwrap().len(), 1, "{assets}");
    assert_eq!(assets[0]["serial_number"], "SN-0042");
    assert_eq!(assets[0]["site"]["name"], "Head office");
}

#[sqlx::test]
async fn an_import_needs_managing_customers_and_files_it_can_read(db: PgPool) {
    use crate::roles::Permission;
    let catalog = role_with(&db, "Catalog", &[Permission::ManageCatalog]).await;
    let other = Client::with_role(&db, "carla@northgate.test", catalog).await;
    let import = serde_json::json!({ "files": [
        { "kind": "customers", "content": "name\nBrightfield\n" },
    ]});
    for uri in ["/api/imports/preview", "/api/imports"] {
        let (status, json) = other.call("POST", uri, Some(import.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{uri}: {json}");
    }

    let api = Client::new(&db).await;
    let unknown = serde_json::json!({ "files": [
        { "kind": "customers", "content": "name,adress\nBrightfield,Via dei Tigli 1\n" },
    ]});
    let (status, json) = api
        .call("POST", "/api/imports/preview", Some(unknown))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");
    assert!(json["error"].as_str().unwrap().contains("adress"), "{json}");
    let (status, json) = api
        .call(
            "POST",
            "/api/imports",
            Some(serde_json::json!({ "files": [] })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{json}");

    // Files larger than other requests are taken, up to a limit.
    let notes = "Long notes. ".repeat(300_000);
    let large = serde_json::json!({ "files": [
        { "kind": "customers", "content": format!("name,notes\nBrightfield,{notes}\n") },
    ]});
    let (status, json) = api.call("POST", "/api/imports/preview", Some(large)).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    let too_big = serde_json::json!({ "files": [
        { "kind": "customers", "content": "x".repeat(super::imports::BODY_LIMIT) },
    ]});
    let (status, _) = api
        .call("POST", "/api/imports/preview", Some(too_big))
        .await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
}

/// An agent who replies to requesters sends announcements from a parent ticket and sees each one
/// on the parent, with when it was sent and to whom; an agent who cannot reply is refused, and so
/// is an announcement from a closed parent. Add-ons read the parent without its announcements.
#[sqlx::test]
async fn announcements_are_sent_and_listed_through_the_api(db: PgPool) {
    use crate::roles::Permission;
    let replier = role_with(&db, "Replier", &[Permission::Reply]).await;
    let replier = Client::with_role(&db, "remo@northgate.test", replier).await;
    let worker = role_with(&db, "Worker", &[Permission::WorkTickets]).await;
    let worker = Client::with_role(&db, "wanda@northgate.test", worker).await;
    let own = testing::help_desk(&db).await;
    let brightfield = testing::customer(&db, "Brightfield").await;
    let ada = testing::requester(&db, brightfield, "ada@brightfield.test").await;
    crate::key_requesters::mark(&db, ada, None).await.unwrap();
    let outage = testing::ticket(&db, own, None, "outage@northgate.test").await;
    let child = testing::ticket(&db, brightfield, None, "a@brightfield.test").await;
    testing::attach(&db, child, outage).await.unwrap();
    let uri = format!("/api/tickets/{outage}/announcements");
    let body = Some(serde_json::json!({ "body": "Mail is down; we are on it." }));

    let (status, _) = worker.call("POST", &uri, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "announcing needs replying");
    let (status, sent) = replier.call("POST", &uri, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    assert_eq!(sent["recipients"][0]["address"], "ada@brightfield.test");

    let ticket = worker.get(&format!("/api/tickets/{outage}")).await;
    let listed: Vec<&Value> = ticket["timeline"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "announcement")
        .collect();
    assert_eq!(listed.len(), 1, "{ticket}");
    assert_eq!(listed[0]["body"], "Mail is down; we are on it.");
    assert_eq!(listed[0]["author_name"], "remo");
    assert!(listed[0]["created_at"].is_string(), "{}", listed[0]);
    assert_eq!(listed[0]["recipients"][0]["customer_name"], "Brightfield");
    assert_eq!(
        listed[0]["recipients"][0]["address"],
        "ada@brightfield.test"
    );
    let child_seen = worker.get(&format!("/api/tickets/{child}")).await;
    assert_eq!(child_seen["state"], "open");

    let reader = crate::addons::register(
        &db,
        "reader",
        "http://127.0.0.1:9",
        &[],
        &["tickets:read".into()],
    )
    .await
    .unwrap();
    let bot = Client::new_with_token(&db, &reader.token, replier.agent);
    let seen = bot.get(&format!("/api/addon/tickets/{outage}")).await;
    assert!(!seen.to_string().contains("ada@brightfield.test"), "{seen}");

    Client::new(&db).await.moves(outage, "closed").await;
    let (status, json) = replier.call("POST", &uri, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "from a closed parent: {json}");
}

/// The sign-in page offers the identity provider only when one is configured.
#[sqlx::test]
async fn the_sign_in_page_offers_the_identity_provider_only_when_configured(db: PgPool) {
    let without = Client::anonymous(AppState::for_tests(&db));
    let (status, options) = without.call("GET", "/api/session/options", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        options,
        serde_json::json!({"identity_provider": null, "local_sign_in": true})
    );
    let (status, _) = without
        .call("GET", "/api/session/identity-provider", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = without
        .call(
            "GET",
            "/api/session/identity-provider/callback?code=c&state=s",
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let settings = crate::oidc::Settings {
        issuer: Some("https://login.example.com/realms/staff".to_owned()),
        client_id: Some("helpdesk".to_owned()),
        client_secret: crate::secret::OidcClientSecret::given("invented-secret"),
        label: Some("Northgate".to_owned()),
        authorized_group: None,
        group_claim: "groups".to_owned(),
    };
    let config = crate::oidc::Config::from_settings(settings, Some("https://helpdesk.example.com"))
        .unwrap()
        .unwrap();
    let with = Client::anonymous(AppState {
        identity_provider: Some(crate::oidc::Provider::new(config).unwrap()),
        ..AppState::for_tests(&db)
    });
    let (status, options) = with.call("GET", "/api/session/options", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        options,
        serde_json::json!({"identity_provider": {"label": "Northgate"}, "local_sign_in": true})
    );
}

/// The core of `db` with an identity provider configured at `issuer`, never asked here.
pub fn with_identity_provider(db: &PgPool, issuer: &str) -> AppState {
    let settings = crate::oidc::Settings {
        label: Some("Northgate".to_owned()),
        ..crate::oidc::keycloak::settings(issuer, "helpdesk", "invented-secret")
    };
    let config = crate::oidc::Config::from_settings(settings, Some("https://helpdesk.example.com"))
        .unwrap()
        .unwrap();
    let (provider, activity) = super::identity_provider::connect(config).unwrap();
    AppState {
        identity_provider: Some(provider),
        identity_provider_activity: Some(activity),
        ..AppState::for_tests(db)
    }
}

/// Those who manage agents see how each signs in and when they last did, unlink identities and
/// remove local passwords, under the rules for acting on an agent.
#[sqlx::test]
async fn sign_in_is_administered_through_the_api(db: PgPool) {
    const ISSUER: &str = "https://login.example.com/realms/staff";
    let admin = Client::new(&db)
        .await
        .in_state(with_identity_provider(&db, ISSUER));
    let cli = crate::roles::Grant::command_line();
    let lena = crate::agents::add(
        &db,
        &cli,
        "lena.marsh@example.com",
        "Lena",
        None,
        Some("lena's password"),
    )
    .await
    .unwrap()
    .id;
    let with_password = crate::auth::sign_in(
        &db,
        "lena.marsh@example.com",
        "lena's password",
        crate::auth::tests::now(),
    )
    .await
    .unwrap()
    .unwrap();
    let at_provider = crate::identities::Identity {
        issuer: ISSUER.to_owned(),
        subject: "sub-lena".to_owned(),
        email: Some("lena.marsh@example.com".to_owned()),
        email_verified: true,
        name: Some("Lena Marsh".to_owned()),
        authorized_group: crate::identities::AuthorizedGroup::NotConfigured,
        id_token: None,
    };
    let through = crate::identities::sign_in(&db, &at_provider, crate::auth::tests::now())
        .await
        .unwrap()
        .unwrap()
        .token;
    let lena_listed = || async {
        let agents = admin.get("/api/admin/agents").await;
        agents
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == lena.to_string())
            .unwrap()
            .clone()
    };
    let listed = lena_listed().await;
    assert_eq!(listed["has_local_password"], true, "{listed}");
    assert_eq!(listed["has_linked_identity"], true, "{listed}");
    assert!(listed["last_signed_in_at"].is_string(), "{listed}");
    let works = |token: String| {
        let db = db.clone();
        async move { crate::auth::tests::works(&db, &token).await }
    };

    let (status, json) = admin
        .call(
            "DELETE",
            &format!("/api/admin/agents/{lena}/identity"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert!(!works(through).await);
    assert!(works(with_password.clone()).await);
    assert_eq!(lena_listed().await["has_linked_identity"], false);

    // Linked again at her next sign-in, by her verified address.
    let through = crate::identities::sign_in(&db, &at_provider, crate::auth::tests::now())
        .await
        .unwrap()
        .unwrap()
        .token;
    let (status, json) = admin
        .call(
            "DELETE",
            &format!("/api/admin/agents/{lena}/password"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{json}");
    assert!(!works(with_password).await);
    assert!(works(through).await);
    assert_eq!(lena_listed().await["has_local_password"], false);

    // No password to remove any more, and no identity unlinked from an agent without one; and
    // nobody changes how they sign in themselves.
    for what in ["password", "identity"] {
        let (status, json) = admin
            .call("DELETE", &format!("/api/admin/agents/{lena}/{what}"), None)
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{what}: {json}");
        let (status, json) = admin
            .call(
                "DELETE",
                &format!("/api/admin/agents/{}/{what}", admin.agent),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{what}: {json}");
    }

    // An agent who manages agents, but does not hold every permission of Lena's role.
    let managers = role_with(&db, "Managers", &[crate::roles::Permission::ManageAgents]).await;
    let manager = Client::with_role(&db, "mia@northgate.test", managers)
        .await
        .in_state(with_identity_provider(&db, ISSUER));
    let (status, _) = manager
        .call(
            "DELETE",
            &format!("/api/admin/agents/{lena}/identity"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// The state of the identity provider is shown like the state of the mail, to the agents who
/// view the state of the mail.
#[sqlx::test]
async fn the_state_of_the_identity_provider_is_shown_with_the_state_of_the_mail(db: PgPool) {
    let admin = Client::new(&db).await;
    let without = admin.get("/api/admin/identity-provider").await;
    assert_eq!(
        without,
        serde_json::json!({
            "openid_connect": null,
            "local_sign_in": true,
            "portal": {"email_link": true, "identity_provider": null},
        })
    );

    let admin = admin.in_state(with_identity_provider(
        &db,
        "https://login.example.com/realms/staff",
    ));
    let with = admin.get("/api/admin/identity-provider").await;
    assert_eq!(
        with,
        serde_json::json!({
            "openid_connect": {
                "label": "Northgate",
                "activity": {
                    "server": "https://login.example.com/realms/staff",
                    "last_success_at": null,
                    "last_error": null,
                    "last_error_at": null,
                },
            },
            "local_sign_in": true,
            "portal": {"email_link": true, "identity_provider": null},
        })
    );

    let mail = role_with(&db, "Mail", &[crate::roles::Permission::ViewMail]).await;
    let watcher = Client::with_role(&db, "wim@northgate.test", mail).await;
    watcher.get("/api/admin/identity-provider").await;
}

#[tokio::test]
async fn a_core_that_stops_waits_for_the_work_it_answered_for() {
    let tracker = tokio_util::task::TaskTracker::new();
    let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = done.clone();
    tracker.spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
    });

    let finished = super::finish_after_answers(&tracker, std::time::Duration::from_secs(5)).await;

    assert!(finished);
    assert!(done.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn a_core_that_stops_waits_for_the_work_it_answered_for_only_so_long() {
    let tracker = tokio_util::task::TaskTracker::new();
    tracker.spawn(std::future::pending::<()>());

    let finished =
        super::finish_after_answers(&tracker, std::time::Duration::from_millis(50)).await;

    assert!(!finished);
}
