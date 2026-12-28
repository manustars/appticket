//! Fixtures for database tests.

use sqlx::PgPool;
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result};
use crate::outbound::Sender;

/// The sentence of a refusal by a rule, failing the test on anything else.
pub fn refusal<T: std::fmt::Debug>(result: Result<T>) -> String {
    match result {
        Err(Error::Rule(why)) => why,
        other => panic!("not refused by a rule: {other:?}"),
    }
}

/// The help desk's own organization.
pub async fn help_desk(db: &PgPool) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO customers (id, name, is_help_desk) VALUES ($1, 'Northgate', true)")
        .bind(id)
        .execute(db)
        .await
        .unwrap();
    id
}

pub async fn customer(db: &PgPool, name: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO customers (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(db)
        .await
        .unwrap();
    id
}

/// The asset kind with that name, added (staying at its site) when the list does not have it.
pub async fn asset_kind(db: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO asset_kinds (id, name) VALUES ($1, $2)
         ON CONFLICT (lower(name)) DO UPDATE SET name = asset_kinds.name
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(name)
    .fetch_one(db)
    .await
    .unwrap()
}

/// An add-on called `name`, whose token may write the assets it supplies.
pub async fn addon(db: &PgPool, name: &str) -> crate::addons::Registered {
    crate::addons::register(
        db,
        name,
        "http://127.0.0.1:9",
        &[],
        &[crate::addons::CATALOG_WRITE.into()],
    )
    .await
    .unwrap()
}

/// An asset of the customer, of the named kind.
pub async fn asset(db: &PgPool, customer: Uuid, kind: &str, name: &str) -> Uuid {
    let kind = asset_kind(db, kind).await;
    crate::catalog::create_asset(db, customer, &asset_fields(kind, name))
        .await
        .unwrap()
}

/// Whether some connection to the test's database comes to wait for a lock it has not been
/// granted, within ten seconds.
pub async fn some_statement_waits_for_a_lock(db: &PgPool) -> bool {
    statements_wait_for_locks(db, 1).await
}

/// Whether `count` connections to the test's database, or more, come to wait at once for locks
/// they have not been granted, within ten seconds.
pub async fn statements_wait_for_locks(db: &PgPool, count: i64) -> bool {
    for _ in 0..200 {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE NOT l.granted AND a.datname = current_database()",
        )
        .fetch_one(db)
        .await
        .unwrap();
        if waiting >= count {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

/// An asset of the customer, of the named kind, given to `holder`.
pub async fn held_asset(db: &PgPool, customer: Uuid, kind: &str, name: &str, holder: Uuid) -> Uuid {
    let kind = asset_kind(db, kind).await;
    let fields = crate::catalog::AssetFields {
        holder_id: Some(holder),
        ..asset_fields(kind, name)
    };
    crate::catalog::create_asset(db, customer, &fields)
        .await
        .unwrap()
}

/// An asset of `kind` called `name`, with no serial number, site or holder.
pub fn asset_fields(kind: Uuid, name: &str) -> crate::catalog::AssetFields {
    asset_details(kind, name, None, None, None)
}

/// An asset of `kind` called `name`, with the serial number, site and holder given.
pub fn asset_details(
    kind: Uuid,
    name: &str,
    serial_number: Option<&str>,
    site_id: Option<Uuid>,
    holder_id: Option<Uuid>,
) -> crate::catalog::AssetFields {
    crate::catalog::AssetFields {
        kind_id: kind,
        name: name.to_owned(),
        serial_number: serial_number.map(str::to_owned),
        site_id,
        holder_id,
    }
}

/// A requester with one address.
pub async fn requester(db: &PgPool, customer: Uuid, email: &str) -> Uuid {
    let mut tx = db.begin().await.unwrap();
    let id = crate::requesters::create(&mut tx, customer, email, None, &CustomerAccess::All)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    id
}

/// A message received on the ticket from `from`.
pub async fn message_from(db: &PgPool, number: i64, from: &str) {
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, from_address, subject, body_text, created_at)
         SELECT $1, id, 'inbound', $3, 'Printer jams', 'Still jams.', $4
         FROM tickets WHERE number = $2",
    )
    .bind(Uuid::new_v4())
    .bind(number)
    .bind(from)
    .bind(Clock::system().now())
    .execute(db)
    .await
    .unwrap();
}

pub async fn agent(db: &PgPool, email: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, email, name, password_hash, role_id)
         VALUES ($1, $2, $3, 'x', (SELECT id FROM roles WHERE is_administrator))",
    )
    .bind(id)
    .bind(email)
    .bind(email.split('@').next().unwrap())
    .execute(db)
    .await
    .unwrap();
    id
}

/// A ticket with one received message; returns its number.
pub async fn ticket(db: &PgPool, customer: Uuid, requester: Option<Uuid>, message_id: &str) -> i64 {
    let insert = "INSERT INTO tickets (id, origin, customer_id, requester_id, title, created_at,
                                       turn_since)
                  VALUES ($1, 'mail', $2, $3, 'Printer jams', $4, $4) RETURNING number";
    ticket_by(db, insert, customer, requester, message_id).await
}

/// [`ticket`] in a database of before tickets had an origin (migration 0074), for the tests of the
/// upgrades from before.
pub async fn ticket_without_origin(
    db: &PgPool,
    customer: Uuid,
    requester: Option<Uuid>,
    message_id: &str,
) -> i64 {
    let insert = "INSERT INTO tickets (id, customer_id, requester_id, title, created_at)
                  VALUES ($1, $2, $3, 'Printer jams', $4) RETURNING number";
    ticket_by(db, insert, customer, requester, message_id).await
}

async fn ticket_by(
    db: &PgPool,
    insert: &'static str,
    customer: Uuid,
    requester: Option<Uuid>,
    message_id: &str,
) -> i64 {
    let id = Uuid::new_v4();
    let at = Clock::system().now();
    let number: i64 = sqlx::query_scalar(insert)
        .bind(id)
        .bind(customer)
        .bind(requester)
        .bind(at)
        .fetch_one(db)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO messages (id, ticket_id, direction, rfc_message_id, from_address, subject,
                               body_text, created_at)
         VALUES ($1, $2, 'inbound', $3, 'someone@brightfield.test', 'Printer jams', 'It jams.', $4)",
    )
    .bind(Uuid::new_v4())
    .bind(id)
    .bind(message_id)
    .bind(at)
    .execute(db)
    .await
    .unwrap();
    number
}

/// Makes the ticket `child` a child of `parent`, by an agent of their own added for it.
pub async fn attach(db: &PgPool, child: i64, parent: i64) -> crate::error::Result<()> {
    let agent = agent(db, &format!("{}@northgate.test", Uuid::new_v4())).await;
    crate::parents::attach(db, child, parent, agent).await
}

/// A message waiting in the inbox; returns its id.
pub async fn inbox_message(db: &PgPool, from: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO messages (id, direction, from_address, subject, body_text, created_at)
         VALUES ($1, 'inbound', $2, 'Question', 'Hello.', $3)",
    )
    .bind(id)
    .bind(from)
    .bind(Clock::system().now())
    .execute(db)
    .await
    .unwrap();
    id
}

pub fn sender() -> Sender {
    Sender::new("helpdesk@helpdesk.test", "Help desk").unwrap()
}

pub async fn state(db: &PgPool, number: i64) -> String {
    sqlx::query_scalar("SELECT state FROM tickets WHERE number = $1")
        .bind(number)
        .fetch_one(db)
        .await
        .unwrap()
}

/// The agent desk@northgate.test, an Administrator, added the first time: who changes a ticket where
/// a test does not say who.
pub async fn desk(db: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO agents (id, email, name, password_hash, role_id)
         VALUES ($1, 'desk@northgate.test', 'desk', 'x',
                 (SELECT id FROM roles WHERE is_administrator))
         ON CONFLICT (email) DO UPDATE SET email = agents.email
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .fetch_one(db)
    .await
    .unwrap()
}

/// Moves the ticket to `state` as [`desk`], to Waiting for the customer, and to Resolved or Closed as
/// before a solution was asked for.
pub async fn set_state(
    db: &PgPool,
    number: i64,
    state: crate::tickets::TicketState,
) -> crate::error::Result<()> {
    use crate::waiting::{NewState, WaitingReason};
    let waiting = state == crate::tickets::TicketState::Waiting;
    let to = NewState::asked(state, waiting.then_some(WaitingReason::Customer), None)?;
    crate::tickets::set_state_as_before(db, &Clock::system(), number, to, desk(db).await).await
}

/// Assigns the ticket to `agent`, or to nobody, as [`desk`].
pub async fn assign(db: &PgPool, number: i64, agent: Option<Uuid>) -> crate::error::Result<()> {
    let from = sqlx::query_scalar("SELECT assignee_id FROM tickets WHERE number = $1")
        .bind(number)
        .fetch_one(db)
        .await
        .unwrap();
    let assigning = crate::tickets::Assigning {
        from,
        to: agent,
        by: desk(db).await,
    };
    crate::tickets::assign(db, &Clock::system(), number, assigning).await
}

/// Deactivates the agent as `hd agent deactivate` does, which no agent makes; how many tickets lost them.
pub async fn deactivate(db: &PgPool, agent: Uuid) -> crate::error::Result<u64> {
    let cli = crate::roles::Grant::command_line();
    crate::agents::deactivate(db, &Clock::system(), &cli, None, agent).await
}

/// Lets a test change a ticket's state, priority, customer or assignee in the database itself, past the
/// core and so without its history, which the database otherwise refuses (migrations 0076 and 0089).
pub async fn let_tickets_change_past_the_core(db: &PgPool) {
    sqlx::query("ALTER TABLE tickets DISABLE TRIGGER tickets_changes_are_in_their_history")
        .execute(db)
        .await
        .unwrap();
}

/// The data of every `ticket.state_changed` event recorded, oldest first and, within one
/// transaction, by ticket number.
pub async fn state_changes(db: &PgPool) -> Vec<serde_json::Value> {
    sqlx::query_scalar(
        "SELECT data FROM events WHERE kind = 'ticket.state_changed'
         ORDER BY created_at, (data->>'ticket_number')::bigint",
    )
    .fetch_all(db)
    .await
    .unwrap()
}

/// What a fake add-on does when asked for an asset's live details, or for the bulk read of its
/// asset states.
#[derive(Clone)]
pub enum Answer {
    /// 200 with this body.
    Json(serde_json::Value),
    /// After this long, 200 with this body.
    Late(std::time::Duration, serde_json::Value),
    Status(axum::http::StatusCode),
    /// 200 with a body that is not JSON.
    Garbage,
    /// 307 to this URL.
    Redirect(String),
}

/// The references a fake add-on was asked for, with the headers of each request.
pub type Asked = std::sync::Arc<std::sync::Mutex<Vec<(String, axum::http::HeaderMap)>>>;

/// A fake add-on on a local port that answers every `GET /assets/{reference}` as `answer` says
/// for that reference. Returns its URL and what it was asked.
pub async fn fake_addon(
    answer: impl Fn(&str) -> Answer + Clone + Send + Sync + 'static,
) -> (String, Asked) {
    let (app, asked) = fake_addon_routes(answer);
    (serve(app).await, asked)
}

/// The routes of [`fake_addon`], for a fake add-on that serves more routes besides them, and what
/// it was asked.
pub fn fake_addon_routes(
    answer: impl Fn(&str) -> Answer + Clone + Send + Sync + 'static,
) -> (axum::Router, Asked) {
    let asked = Asked::default();
    let app = axum::Router::new().route(
        "/assets/{reference}",
        axum::routing::get({
            let asked = asked.clone();
            move |axum::extract::Path(reference): axum::extract::Path<String>,
                  headers: axum::http::HeaderMap| async move {
                asked.lock().unwrap().push((reference.clone(), headers));
                respond(answer(&reference)).await
            }
        }),
    );
    (app, asked)
}

/// What a fake add-on sends for `answer`.
async fn respond(answer: Answer) -> axum::response::Response {
    use axum::response::IntoResponse;
    match answer {
        Answer::Json(body) => axum::Json(body).into_response(),
        Answer::Late(wait, body) => {
            tokio::time::sleep(wait).await;
            axum::Json(body).into_response()
        }
        Answer::Status(status) => status.into_response(),
        Answer::Garbage => "<html>not live details</html>".into_response(),
        Answer::Redirect(to) => axum::response::Redirect::temporary(&to).into_response(),
    }
}

/// The headers of each bulk read of asset states a fake add-on was asked, in order.
pub type BulkAsked = std::sync::Arc<std::sync::Mutex<Vec<axum::http::HeaderMap>>>;

/// A fake add-on on a local port that answers every `GET /assets`, the bulk read of its asset
/// states, as `bulk` says at that moment, and the live details of each asset as
/// [`live_details_answer`]. Returns its URL, the bulk reads it was asked and the live details it
/// was asked, so that a test sees that the asset list never asks for them.
pub async fn fake_bulk_addon(
    bulk: impl Fn() -> Answer + Clone + Send + Sync + 'static,
) -> (String, BulkAsked, Asked) {
    let (live_details, asked) = fake_addon_routes(|_| Answer::Json(live_details_answer()));
    let bulk_asked = BulkAsked::default();
    let app = live_details.route(
        "/assets",
        axum::routing::get({
            let bulk_asked = bulk_asked.clone();
            move |headers: axum::http::HeaderMap| async move {
                bulk_asked.lock().unwrap().push(headers);
                respond(bulk()).await
            }
        }),
    );
    (serve(app).await, bulk_asked, asked)
}

/// Serves `app` on a local port; returns its URL.
pub async fn serve(app: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

/// An add-on called `name` at `url`, whose token may write the assets it supplies.
pub async fn addon_at(db: &PgPool, name: &str, url: &str) -> crate::addons::Registered {
    crate::addons::register(db, name, url, &[], &[crate::addons::CATALOG_WRITE.into()])
        .await
        .unwrap()
}

/// An asset of `customer` called `name` that `addon` supplied with `reference`.
pub async fn supplied_asset(
    db: &PgPool,
    customer: Uuid,
    name: &str,
    addon: &str,
    reference: &str,
) -> Uuid {
    let asset = asset(db, customer, "Server", name).await;
    sqlx::query("UPDATE assets SET source_addon = $2, source_ref = $3 WHERE id = $1")
        .bind(asset)
        .bind(addon)
        .bind(reference)
        .execute(db)
        .await
        .unwrap();
    asset
}

/// Links `addon` to the asset with `reference`, as agents do: the add-on supplies an asset with
/// the same name, and an agent accepts the link proposal the core records.
pub async fn link_addon(db: &PgPool, asset: Uuid, addon: &str, reference: &str) {
    let shown = crate::catalog::asset(db, asset).await.unwrap();
    let details = crate::supplied_assets::SuppliedDetails {
        kind: shown.kind,
        name: shown.name,
        serial_number: shown.serial_number,
        hardware_uuid: None,
        site: None,
    };
    let crate::supplied_assets::Supplied::LinkProposed(proposal) =
        crate::supplied_assets::supply(db, addon, shown.customer_id, reference, &details)
            .await
            .unwrap()
    else {
        panic!("{addon} supplied an asset of its own instead of proposing a link");
    };
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO agents (id, email, name, password_hash, role_id)
         VALUES ($1, 'catalog@northgate.test', 'catalog', 'x',
                 (SELECT id FROM roles WHERE is_administrator))
         ON CONFLICT (email) DO UPDATE SET email = agents.email
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .fetch_one(db)
    .await
    .unwrap();
    crate::asset_link_proposals::accept(db, proposal.id, agent)
        .await
        .unwrap();
}

/// Live details as a fake add-on answers them: a warning, two fields (one label only in
/// English, as a single string) and a link.
pub fn live_details_answer() -> serde_json::Value {
    serde_json::json!({
        "state": "warning",
        "fields": [
            {"label": {"en": "Disk /var", "it": "Disco /var"}, "value": "91% full"},
            {"label": "Uptime", "value": "12 days"}
        ],
        "links": [
            {"label": {"en": "Open in Watchtower"},
             "url": "https://watchtower.example.com/hosts/1042"}
        ]
    })
}
