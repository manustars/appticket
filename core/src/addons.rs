//! Add-ons (ADR 0005): their registration, the events the core records and delivers to them,
//! signed with a secret shared with each add-on, and the tokens they use to call the core.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hmac::{Hmac, KeyInit, Mac};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::error::{Error, Result, rule};

/// Event kinds the core records.
pub const EVENT_KINDS: &[&str] = &[MESSAGE_RECEIVED, TICKET_OPENED, TICKET_STATE_CHANGED];
/// A message arrived and was routed to a ticket or to the inbox.
pub const MESSAGE_RECEIVED: &str = "message.received";
/// An agent opened a ticket, by hand or from an inbox message, or an add-on opened one.
pub const TICKET_OPENED: &str = "ticket.opened";
/// A ticket's state changed: [`crate::tickets::TicketStateChanged`].
pub const TICKET_STATE_CHANGED: &str = "ticket.state_changed";

/// What an add-on's token may do.
pub const SCOPES: &[&str] = &[
    DIRECTORY_READ,
    TICKETS_READ,
    PROPOSALS_WRITE,
    CATALOG_WRITE,
    TICKETS_WRITE,
    NAMES_WRITE,
    CONFLICTS_WRITE,
    REMOTE_SESSIONS_WRITE,
];
/// Read customers and their assets.
pub const DIRECTORY_READ: &str = "directory:read";
/// Read tickets.
pub const TICKETS_READ: &str = "tickets:read";
/// Make proposals.
pub const PROPOSALS_WRITE: &str = "proposals:write";
/// Create, update and retire the assets the add-on is the source of.
pub const CATALOG_WRITE: &str = "catalog:write";
/// Open tickets without a requester, add notes to tickets and resolve the tickets it opened.
pub const TICKETS_WRITE: &str = "tickets:write";
/// Replace the name list of the add-on's system, which customers' external references are
/// picked from.
pub const NAMES_WRITE: &str = "names:write";
/// Replace the list of conflicts the add-on reports, which those who manage add-ons read in its
/// state.
pub const CONFLICTS_WRITE: &str = "conflicts:write";
/// Say that a remote session the add-on opened has ended.
pub const REMOTE_SESSIONS_WRITE: &str = "remote_sessions:write";

/// After this many failed attempts a delivery stops being retried.
pub const MAX_ATTEMPTS: i32 = 12;

/// Header names of an event delivery.
pub const HEADER_EVENT_ID: &str = "hd-event-id";
pub const HEADER_TIMESTAMP: &str = "hd-timestamp";
pub const HEADER_SIGNATURE: &str = "hd-signature";

/// The credentials of an add-on, shown once: when it is registered, and when it is issued new
/// ones.
#[derive(Debug)]
pub struct Registered {
    pub id: Uuid,
    /// For the add-on's calls to the core: `Authorization: Bearer <token>`.
    pub token: String,
    /// To check the signature of the events it receives.
    pub event_secret: String,
}

fn random() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// An add-on's URL as the core keeps it: http or https, without a trailing slash, since the core
/// appends `/events` and `/assets/…` to it.
fn addon_url(url: &str) -> Result<String> {
    let parsed = url::Url::parse(url).map_err(|_| Error::Rule(format!("{url:?} is not a URL")))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return rule("an add-on's URL must use http or https");
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// The names an add-on is known by.
#[derive(sqlx::FromRow)]
struct Names {
    id: Uuid,
    name: String,
    display_name: Option<String>,
}

/// The names of every add-on, those switched off included, by registered name. Giving a display
/// name and registering an add-on take their turn here, each until its transaction ends, so that
/// no two add-ons come to have one name at the same moment. The turn is taken before the add-on's
/// row, and nothing that holds an add-on's row waits for it; the longest it is kept is for a change
/// of that add-on's URL or secrets, which waits for a delivery under way
/// ([`retry_undelivered`]).
async fn lock_names(tx: &mut Transaction<'_, Postgres>) -> Result<Vec<Names>> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, 0)")
        .bind(crate::advisory_locks::ADDON_NAMES)
        .execute(&mut **tx)
        .await?;
    Ok(
        sqlx::query_as("SELECT id, name, display_name FROM addons ORDER BY name")
            .fetch_all(&mut **tx)
            .await?,
    )
}

/// Whether two names of add-ons read the same, case aside. Compared here and not in the database,
/// whose locale may know the letters of ASCII alone. Through upper case and back, so that letters
/// with more than one lower case, or an upper case of several letters, are the same too.
fn read_the_same(one: &str, other: &str) -> bool {
    let folded = |name: &str| name.to_lowercase().to_uppercase().to_lowercase();
    folded(one) == folded(other)
}

/// Registers an add-on, unless its name is that of another or reads as the display name another
/// one shows.
pub async fn register(
    db: &PgPool,
    name: &str,
    url: &str,
    events: &[String],
    scopes: &[String],
) -> Result<Registered> {
    let url = addon_url(url)?;
    if let Some(kind) = events.iter().find(|k| !EVENT_KINDS.contains(&k.as_str())) {
        return rule(format!("unknown event kind {kind:?}"));
    }
    if let Some(scope) = scopes.iter().find(|s| !SCOPES.contains(&s.as_str())) {
        return rule(format!("unknown scope {scope:?}"));
    }
    let mut tx = db.begin().await?;
    let addons = lock_names(&mut tx).await?;
    if addons.iter().any(|a| a.name == name) {
        return rule(format!("there is already an add-on called {name}"));
    }
    for other in &addons {
        if let Some(shown) = &other.display_name
            && read_the_same(shown, name)
        {
            return rule(format!(
                "the add-on {} already shows {} as its display name: register this one under \
                 another name, so that agents tell the two apart",
                other.name,
                crate::live_details::quoted(shown)
            ));
        }
    }
    let registered = Registered {
        id: Uuid::new_v4(),
        token: random(),
        event_secret: random(),
    };
    sqlx::query(
        "INSERT INTO addons (id, name, url, event_secret, token_hash, events, scopes)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(registered.id)
    .bind(name)
    .bind(&url)
    .bind(&registered.event_secret)
    .bind(token_hash(&registered.token))
    .bind(events)
    .bind(scopes)
    .execute(&mut *tx)
    .await
    .map_err(|e| match e {
        sqlx::Error::Database(d) if d.constraint() == Some("addons_name_check") => Error::Rule(
            "an add-on's name is 2 to 40 lowercase letters, digits or dashes, starting with a letter"
                .into(),
        ),
        other => other.into(),
    })?;
    tx.commit().await?;
    Ok(registered)
}

/// Switches an add-on on or off. While it is off its token is refused and its events wait.
pub async fn set_enabled(db: &PgPool, name: &str, enabled: bool) -> Result<()> {
    let changed = sqlx::query("UPDATE addons SET enabled = $2 WHERE name = $1")
        .bind(name)
        .bind(enabled)
        .execute(db)
        .await?
        .rows_affected();
    if changed == 0 {
        return Err(Error::NotFound("add-on"));
    }
    Ok(())
}

/// Makes the add-on's undelivered events due at once, with their failed attempts forgotten:
/// they failed at the URL or with the event secret the add-on had before, and would otherwise
/// wait out their delay, or never be attempted again once given up. A delivery in flight keeps
/// its row locked while it sends ([`deliver_due`] selects it FOR UPDATE), so the reset waits for
/// it: the command or the request that changes the add-on can take up to the delivery's timeout
/// (10 seconds).
async fn retry_undelivered(tx: &mut Transaction<'_, Postgres>, addon: Uuid) -> Result<()> {
    sqlx::query(
        "UPDATE event_deliveries SET attempts = 0, last_error = NULL, next_attempt_at = NULL
         WHERE addon_id = $1 AND delivered_at IS NULL",
    )
    .bind(addon)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Changes where the core reaches an add-on, for its events and the reads of live details, from
/// the next one on. Its undelivered events are retried there at once.
pub async fn set_url(db: &PgPool, name: &str, url: &str) -> Result<()> {
    let url = addon_url(url)?;
    let mut tx = db.begin().await?;
    let id: Uuid = sqlx::query_scalar("UPDATE addons SET url = $2 WHERE name = $1 RETURNING id")
        .bind(name)
        .bind(&url)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound("add-on"))?;
    retry_undelivered(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

/// The longest display name an add-on gives, in characters once trimmed.
pub const MAX_DISPLAY_NAME: usize = 50;

/// Keeps the name of its system the add-on `addon` gives, as it is written, such as
/// "MeshCentral", which agents read wherever it is named: trimmed, at most [`MAX_DISPLAY_NAME`]
/// characters and without control characters. An empty one, or none, means it gives none, and
/// agents read its registered name. One that reads as the registered name or the display name of
/// another add-on is refused; the one the add-on has already is not checked again, so that add-ons
/// that read the same since before this rule go on giving theirs at every start.
pub async fn set_display_name(db: &PgPool, addon: Uuid, display_name: Option<&str>) -> Result<()> {
    let display_name = match display_name.map(str::trim).filter(|n| !n.is_empty()) {
        None => None,
        Some(given) => Some(crate::name_lists::trimmed(given, MAX_DISPLAY_NAME, || {
            format!("the display name {}", crate::live_details::quoted(given))
        })?),
    };
    let mut tx = db.begin().await?;
    let addons = lock_names(&mut tx).await?;
    if addons
        .iter()
        .any(|a| a.id == addon && a.display_name.as_deref() == display_name)
    {
        return Ok(());
    }
    if let Some(given) = display_name
        && let Some(other) = addons.iter().find(|a| {
            a.id != addon
                && (read_the_same(&a.name, given)
                    || a.display_name
                        .as_deref()
                        .is_some_and(|shown| read_the_same(shown, given)))
        })
    {
        return rule(format!(
            "the add-on {} already has the name {}: give one that tells the two apart",
            other.name,
            crate::live_details::quoted(given)
        ));
    }
    sqlx::query("UPDATE addons SET display_name = $2 WHERE id = $1")
        .bind(addon)
        .bind(display_name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The display names add-ons gave, by their names; an add-on that gave none is not there.
pub async fn display_names(db: &PgPool) -> Result<std::collections::HashMap<String, String>> {
    let given: Vec<(String, String)> =
        sqlx::query_as("SELECT name, display_name FROM addons WHERE display_name IS NOT NULL")
            .fetch_all(db)
            .await?;
    Ok(given.into_iter().collect())
}

/// The SQL sub-select of the display name the add-on whose name is in the column `$name` gave, null
/// when it gave none; [`shown_name`] then gives what agents read. Its alias, `named_addon`, shadows
/// none of the query it is put into. Expands to a literal, to put into `concat!`.
macro_rules! display_name_of {
    ($name:literal) => {
        concat!(
            "(SELECT named_addon.display_name FROM addons named_addon WHERE named_addon.name = ",
            $name,
            ")"
        )
    };
}
pub(crate) use display_name_of;

/// The name agents read for the add-on `name`, in the core's sentences to them, when it gave
/// `display_name`: that one, else `name` as registered. The UI writes the registered name with a
/// capital letter instead.
pub fn shown_name<'a>(name: &'a str, display_name: Option<&'a str>) -> &'a str {
    display_name.unwrap_or(name)
}

/// [`shown_name`] for the add-on `name`, read from the database.
pub async fn read_shown_name<'e>(db: impl sqlx::PgExecutor<'e>, name: &str) -> Result<String> {
    let given: Option<String> =
        sqlx::query_scalar("SELECT display_name FROM addons WHERE name = $1")
            .bind(name)
            .fetch_optional(db)
            .await?
            .flatten();
    Ok(shown_name(name, given.as_deref()).to_owned())
}

/// Issues an add-on a new token and a new event secret, shown once: its old token is refused
/// from then on, and its undelivered events, retried at once, go out signed with the new event
/// secret, as do the core's reads of its live details.
pub async fn new_token(db: &PgPool, name: &str) -> Result<Registered> {
    let mut tx = db.begin().await?;
    let token = random();
    let event_secret = random();
    let id: Uuid = sqlx::query_scalar(
        "UPDATE addons SET token_hash = $2, event_secret = $3 WHERE name = $1 RETURNING id",
    )
    .bind(name)
    .bind(token_hash(&token))
    .bind(&event_secret)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Error::NotFound("add-on"))?;
    retry_undelivered(&mut tx, id).await?;
    tx.commit().await?;
    Ok(Registered {
        id,
        token,
        event_secret,
    })
}

/// An add-on as the command line and those who manage add-ons see it; never its secrets.
#[derive(Debug, serde::Serialize, utoipa::ToSchema, sqlx::FromRow)]
pub struct AddonRow {
    pub name: String,
    /// The name of its system it gave, as agents read it, such as "MeshCentral"; none until it
    /// gives one, and agents then read its name.
    pub display_name: Option<String>,
    pub url: String,
    /// Event kinds it receives.
    pub events: Vec<String>,
    /// What its token may do.
    pub scopes: Vec<String>,
    pub enabled: bool,
    /// Events not yet delivered.
    pub pending: i64,
    /// Undelivered events whose delivery has failed at least once.
    pub failing: i64,
    /// Why the latest failed delivery failed.
    pub last_error: Option<String>,
}

/// An add-on with its state, as those who manage add-ons see it: its deliveries, the names of its
/// system no external reference covers and the conflicts it reports.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AddonState {
    #[serde(flatten)]
    pub addon: AddonRow,
    /// The name list the add-on last sent, with the names no external reference covers; none
    /// until it sends one.
    pub names: Option<crate::name_lists::NameListState>,
    /// The conflicts the add-on last reported; none until it reports any.
    pub conflicts: Option<crate::conflicts::ConflictList>,
}

/// Every add-on with its deliveries.
pub async fn list(db: &PgPool) -> Result<Vec<AddonRow>> {
    Ok(sqlx::query_as(
        "SELECT a.name, a.display_name, a.url, a.events, a.scopes, a.enabled,
                (SELECT count(*) FROM event_deliveries d
                 WHERE d.addon_id = a.id AND d.delivered_at IS NULL) AS pending,
                (SELECT count(*) FROM event_deliveries d
                 WHERE d.addon_id = a.id AND d.delivered_at IS NULL AND d.attempts > 0) AS failing,
                (SELECT d.last_error FROM event_deliveries d
                 WHERE d.addon_id = a.id AND d.delivered_at IS NULL AND d.last_error IS NOT NULL
                 ORDER BY d.next_attempt_at DESC NULLS LAST LIMIT 1) AS last_error
         FROM addons a ORDER BY a.name",
    )
    .fetch_all(db)
    .await?)
}

/// Every add-on with its deliveries and its state.
pub async fn states(db: &PgPool) -> Result<Vec<AddonState>> {
    let addons = list(db).await?;
    let mut names = crate::name_lists::states(db).await?;
    let mut conflicts = crate::conflicts::lists(db).await?;
    Ok(addons
        .into_iter()
        .map(|addon| AddonState {
            names: names.remove(&addon.name),
            conflicts: conflicts.remove(&addon.name),
            addon,
        })
        .collect())
}

/// The order of add-ons for live details: when two add-ons of an asset give the same standard
/// measure, agents read the value of the one that comes first, unless it is old and a later one's
/// is current (ADR 0018). The add-ons in the order set last, then those it does not name,
/// registered since, in the order of registration; every add-on once.
pub async fn live_details_order(db: &PgPool) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT a.name FROM addons a, installation_settings s
         ORDER BY array_position(s.live_details_order, a.name) NULLS LAST, a.created_at, a.name",
    )
    .fetch_all(db)
    .await?)
}

/// Sets the order of add-ons for live details: every add-on, each once. An order that names an
/// add-on that does not exist, names one twice or leaves one out, as when one was registered
/// after the list it was made from was read, is refused. Of two orders set at once, the one set
/// last stays: the setting is locked while it is checked and changed.
pub async fn set_live_details_order(db: &PgPool, order: &[String]) -> Result<()> {
    let mut tx = db.begin().await?;
    sqlx::query("SELECT 1 FROM installation_settings FOR UPDATE")
        .execute(&mut *tx)
        .await?;
    let addons: Vec<String> = sqlx::query_scalar("SELECT name FROM addons ORDER BY created_at")
        .fetch_all(&mut *tx)
        .await?;
    let mut named = std::collections::HashSet::new();
    for name in order {
        if !addons.contains(name) {
            return rule(format!(
                "the order names {}, which is no add-on: reload the add-ons and list each of them \
                 once",
                crate::live_details::quoted(name)
            ));
        }
        if !named.insert(name) {
            let addon = read_shown_name(&mut *tx, name).await?;
            return rule(format!(
                "the order names the add-on {addon} twice: list each add-on once"
            ));
        }
    }
    if let Some(left_out) = addons.iter().find(|name| !named.contains(name)) {
        let left_out = read_shown_name(&mut *tx, left_out).await?;
        return rule(format!(
            "the order leaves out the add-on {left_out}: reload the add-ons, as one may have been \
             registered since, and list each of them once"
        ));
    }
    sqlx::query("UPDATE installation_settings SET live_details_order = $1")
        .bind(order)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Records an event in the caller's transaction, for every add-on that receives its kind.
pub async fn emit(tx: &mut Transaction<'_, Postgres>, kind: &str, data: Value) -> Result<()> {
    debug_assert!(EVENT_KINDS.contains(&kind), "unknown event kind {kind}");
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO events (id, kind, data) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(kind)
        .bind(&data)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO event_deliveries (event_id, addon_id)
         SELECT $1, id FROM addons WHERE $2 = ANY(events)",
    )
    .bind(id)
    .bind(kind)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// The body of an event delivery.
#[derive(Debug, Serialize)]
pub struct Envelope<'a> {
    pub id: Uuid,
    pub kind: &'a str,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    pub data: &'a Value,
}

/// `sha256=<hex>` of HMAC-SHA-256 over `<timestamp>.<body>` with the add-on's secret.
pub fn signature(secret: &str, timestamp: u64, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    mac.update(timestamp.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
}

/// An add-on to ask about an asset, for its live details or a link to it, with the reference it
/// knows the asset by.
/// Not `Debug`: it holds the add-on's event secret.
#[derive(Clone, sqlx::FromRow)]
pub struct ToAsk {
    pub asset_id: Uuid,
    pub addon: String,
    /// The display name the add-on gave, if any, which agents read in place of its name.
    pub display_name: Option<String>,
    pub url: String,
    pub event_secret: String,
    /// A switched-off add-on is not asked: its details are unavailable.
    pub enabled: bool,
    pub reference: String,
}

/// Sends the add-on `one` a request about the asset it knows by its reference: `method` to
/// `<url>/assets/<reference>`, then `path_after_asset` if any, with `body` as JSON if any. The path
/// after the asset is one segment the core fixes, such as `remote-access`, with nothing to
/// percent-encode, so that it is sent as it is signed. It is
/// signed as event deliveries are, with the add-on's event secret, over what is sent in place of
/// the body alone: the method, a space, the path from `/assets/` with the reference as it is, not
/// percent-encoded, and with a body a line feed and the body, such as `GET /assets/<reference>`
/// for live details ([`send_signed`]). The answer's body is still to be read.
pub(crate) async fn send(
    client: &reqwest::Client,
    one: &ToAsk,
    method: reqwest::Method,
    path_after_asset: Option<&'static str>,
    body: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::Response> {
    let mut path = vec!["assets", one.reference.as_str()];
    path.extend(path_after_asset);
    send_signed(client, &one.url, &one.event_secret, method, &path, body).await
}

/// Sends an add-on at `addon_url` `method` to the path of `segments` under that URL, each
/// percent-encoded as one segment, with `body` as JSON if any, signed with its `event_secret` over
/// the method, a space and the path with the segments as they are, not percent-encoded, then with
/// a body a line feed and the body: `GET /assets` for the bulk read of asset states. The answer's
/// body is still to be read.
pub(crate) async fn send_signed(
    client: &reqwest::Client,
    addon_url: &str,
    event_secret: &str,
    method: reqwest::Method,
    segments: &[&str],
    body: Option<Vec<u8>>,
) -> anyhow::Result<reqwest::Response> {
    use anyhow::Context;
    let mut url = url::Url::parse(addon_url).context("the add-on's URL")?;
    url.path_segments_mut()
        .map_err(|()| anyhow::anyhow!("the add-on's URL cannot have a path"))?
        .pop_if_empty()
        .extend(segments);
    let mut signed = format!("{method} /{}", segments.join("/")).into_bytes();
    if let Some(body) = &body {
        signed.push(b'\n');
        signed.extend_from_slice(body);
    }
    let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut request = client
        .request(method, url)
        .header(reqwest::header::ACCEPT, "application/json")
        .header(HEADER_TIMESTAMP, timestamp.to_string())
        .header(
            HEADER_SIGNATURE,
            signature(event_secret, timestamp, &signed),
        );
    if let Some(body) = body {
        request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body);
    }
    Ok(request.send().await?)
}

/// The body of an add-on's answer; one larger than `max` bytes is an error, and is not read on.
pub(crate) async fn read_answer(
    mut response: reqwest::Response,
    max: usize,
) -> anyhow::Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len() + chunk.len() > max {
            anyhow::bail!("the answer is larger than {max} bytes");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Why what an add-on gave is not a URL an agent's browser goes to. It never holds the URL, which
/// may be a link that must not reach the log.
pub(crate) enum NotWebUrl {
    TooLong,
    NotUrl,
    NotHttp,
}

/// `given`, trimmed, parsed as a URL an agent's browser goes to: `http` or `https`, of at most
/// `max` characters as given.
pub(crate) fn web_url(given: &str, max: usize) -> std::result::Result<url::Url, NotWebUrl> {
    let given = given.trim();
    if given.chars().count() > max {
        return Err(NotWebUrl::TooLong);
    }
    let parsed = url::Url::parse(given).map_err(|_| NotWebUrl::NotUrl)?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(NotWebUrl::NotHttp);
    }
    Ok(parsed)
}

/// The client the core calls add-ons with, for every call to them. It follows no redirect: an
/// add-on is called at the URL it is registered at, which the signature is for.
pub fn http_client() -> anyhow::Result<reqwest::Client> {
    crate::http_client::http_client()
}

/// Delivers due events every `interval`, forever.
pub async fn deliver(db: PgPool, client: reqwest::Client, interval: Duration) {
    loop {
        match deliver_due(&db, &client).await {
            Ok(0) => {}
            Ok(n) => tracing::info!(events = n, "delivered events to add-ons"),
            Err(error) => tracing::warn!(error = format!("{error:#}"), "delivering events failed"),
        }
        tokio::time::sleep(interval).await;
    }
}

#[derive(sqlx::FromRow)]
struct Due {
    event_id: Uuid,
    addon_id: Uuid,
    addon: String,
    url: String,
    event_secret: String,
    kind: String,
    data: Value,
    created_at: OffsetDateTime,
    attempts: i32,
}

/// The data of an event as `addon` receives it. The event keeps what every add-on receives; what
/// only some add-ons may read is added here, for each of them: a `ticket.state_changed` about a
/// ticket the add-on opened with a ticket reference carries it. It is the same on every attempt,
/// since a ticket keeps its reference.
async fn data_for(
    tx: &mut Transaction<'_, Postgres>,
    addon: Uuid,
    kind: &str,
    mut data: Value,
) -> anyhow::Result<Value> {
    if kind == TICKET_STATE_CHANGED
        && let Some(fields) = data.as_object_mut()
        && let Some(number) = fields.get("ticket_number").and_then(Value::as_i64)
    {
        let reference: Option<String> = sqlx::query_scalar(
            "SELECT addon_reference FROM tickets
             WHERE number = $1 AND opened_by_addon_id = $2 AND addon_reference IS NOT NULL",
        )
        .bind(number)
        .bind(addon)
        .fetch_optional(&mut **tx)
        .await?;
        if let Some(reference) = reference {
            fields.insert("reference".into(), Value::String(reference));
        }
    }
    Ok(data)
}

/// Delivers every due event to enabled add-ons, one transaction each. Returns how many arrived.
pub async fn deliver_due(db: &PgPool, client: &reqwest::Client) -> anyhow::Result<usize> {
    let mut delivered = 0;
    loop {
        let mut tx = db.begin().await?;
        let due: Option<Due> = sqlx::query_as(
            "SELECT d.event_id, d.addon_id, a.name AS addon, a.url, a.event_secret,
                    e.kind, e.data, e.created_at, d.attempts
             FROM event_deliveries d
             JOIN addons a ON a.id = d.addon_id
             JOIN events e ON e.id = d.event_id
             WHERE d.delivered_at IS NULL AND a.enabled AND d.attempts < $1
               AND coalesce(d.next_attempt_at, e.created_at) <= now()
             ORDER BY e.created_at
             LIMIT 1
             FOR UPDATE OF d SKIP LOCKED",
        )
        .bind(MAX_ATTEMPTS)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(due) = due else {
            return Ok(delivered);
        };
        let data = data_for(&mut tx, due.addon_id, &due.kind, due.data).await?;
        let body = serde_json::to_vec(&Envelope {
            id: due.event_id,
            kind: &due.kind,
            created_at: due.created_at,
            data: &data,
        })?;
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let outcome = client
            .post(format!("{}/events", due.url))
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(HEADER_EVENT_ID, due.event_id.to_string())
            .header(HEADER_TIMESTAMP, timestamp.to_string())
            .header(
                HEADER_SIGNATURE,
                signature(&due.event_secret, timestamp, &body),
            )
            .body(body)
            .send()
            .await
            .map_err(anyhow::Error::from)
            .and_then(|r| {
                if r.status().is_success() {
                    Ok(())
                } else if matches!(r.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                    // Without the address it names, which may hold a secret: the reason is stored
                    // and shown.
                    Err(anyhow::anyhow!(
                        "the add-on's URL answers with a redirect ({}), which the core does not \
                         follow: change the URL to the address the add-on itself answers at",
                        r.status()
                    ))
                } else {
                    Err(anyhow::anyhow!("the add-on answered {}", r.status()))
                }
            });
        match outcome {
            Ok(()) => {
                sqlx::query(
                    "UPDATE event_deliveries SET delivered_at = now(), attempts = attempts + 1,
                            last_error = NULL
                     WHERE event_id = $1 AND addon_id = $2",
                )
                .bind(due.event_id)
                .bind(due.addon_id)
                .execute(&mut *tx)
                .await?;
                delivered += 1;
            }
            Err(error) => {
                let attempts = due.attempts + 1;
                tracing::warn!(addon = %due.addon, event = %due.event_id, attempts,
                    error = format!("{error:#}"), "could not deliver an event");
                let delay = 30.0 * 2f64.powi((attempts - 1).clamp(0, 7)).min(120.0);
                sqlx::query(
                    "UPDATE event_deliveries SET attempts = $3, last_error = $4,
                            next_attempt_at = now() + make_interval(secs => $5)
                     WHERE event_id = $1 AND addon_id = $2",
                )
                .bind(due.event_id)
                .bind(due.addon_id)
                .bind(attempts)
                .bind(format!("{error:#}"))
                .bind(delay.min(3600.0))
                .execute(&mut *tx)
                .await?;
            }
        }
        tx.commit().await?;
    }
}

/// An add-on calling the core with its token.
#[derive(Debug, Clone)]
pub struct Caller {
    pub id: Uuid,
    pub name: String,
    pub scopes: Vec<String>,
}

impl Caller {
    /// Fails unless the add-on's token has `scope`.
    pub fn require(&self, scope: &str) -> Result<()> {
        if self.scopes.iter().any(|s| s == scope) {
            Ok(())
        } else {
            rule(format!("the add-on {} lacks the scope {scope}", self.name))
        }
    }
}

/// The enabled add-on a token belongs to.
pub async fn caller(db: &PgPool, token: &str) -> Result<Option<Caller>> {
    let row: Option<(Uuid, String, Vec<String>)> =
        sqlx::query_as("SELECT id, name, scopes FROM addons WHERE token_hash = $1 AND enabled")
            .bind(token_hash(token))
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(id, name, scopes)| Caller { id, name, scopes }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, http::HeaderMap, routing::post};
    use std::sync::{Arc, Mutex};

    #[test]
    fn the_signature_covers_timestamp_and_body() {
        let a = signature("secret", 1_700_000_000, b"{}");
        assert!(a.starts_with("sha256=") && a.len() == 7 + 64);
        assert_ne!(a, signature("secret", 1_700_000_001, b"{}"));
        assert_ne!(a, signature("secret", 1_700_000_000, b"{ }"));
        assert_ne!(a, signature("other", 1_700_000_000, b"{}"));
    }

    #[sqlx::test]
    async fn names_kinds_and_urls_are_checked(db: PgPool) {
        let kinds = vec![MESSAGE_RECEIVED.to_owned()];
        assert!(
            register(&db, "Assistant", "http://127.0.0.1:1", &kinds, &[])
                .await
                .is_err()
        );
        assert!(
            register(&db, "assistant", "ftp://x.test", &kinds, &[])
                .await
                .is_err()
        );
        assert!(
            register(
                &db,
                "assistant",
                "http://x.test",
                &["ticket.eaten".into()],
                &[]
            )
            .await
            .is_err()
        );
        register(&db, "assistant", "http://x.test/", &kinds, &[])
            .await
            .unwrap();
        assert!(
            register(&db, "assistant", "http://y.test", &kinds, &[])
                .await
                .is_err()
        );
        assert_eq!(list(&db).await.unwrap()[0].url, "http://x.test");
    }

    /// Runs a fake add-on on a local port, emits an event, and checks it arrives signed; then
    /// checks that a switched-off add-on's events wait instead of being attempted.
    #[sqlx::test]
    async fn events_arrive_signed_and_wait_while_the_addon_is_off(db: PgPool) {
        type Seen = Arc<Mutex<Vec<(HeaderMap, Bytes)>>>;
        let seen: Seen = Arc::default();
        let app = Router::new().route(
            "/events",
            post({
                let seen = seen.clone();
                move |headers: HeaderMap, body: Bytes| async move {
                    seen.lock().unwrap().push((headers, body));
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });

        let addon = register(&db, "assistant", &url, &[MESSAGE_RECEIVED.into()], &[])
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        emit(
            &mut tx,
            MESSAGE_RECEIVED,
            serde_json::json!({"subject": "Printer jams"}),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();

        let client = http_client().unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 1);
        let (headers, body) = seen.lock().unwrap().pop().unwrap();
        let timestamp: u64 = headers[HEADER_TIMESTAMP].to_str().unwrap().parse().unwrap();
        assert_eq!(
            headers[HEADER_SIGNATURE].to_str().unwrap(),
            signature(&addon.event_secret, timestamp, &body)
        );
        let envelope: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(envelope["kind"], MESSAGE_RECEIVED);
        assert_eq!(envelope["data"]["subject"], "Printer jams");

        set_enabled(&db, "assistant", false).await.unwrap();
        assert!(
            caller(&db, &addon.token).await.unwrap().is_none(),
            "token refused while off"
        );
        let mut tx = db.begin().await.unwrap();
        emit(&mut tx, MESSAGE_RECEIVED, serde_json::json!({}))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 0);
        assert_eq!(list(&db).await.unwrap()[0].pending, 1, "the event waits");
        set_enabled(&db, "assistant", true).await.unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 1);
        assert!(caller(&db, &addon.token).await.unwrap().is_some());
    }

    /// What a fake add-on received: each event delivery's headers and body, and the references
    /// of the live details it was asked for, with each request's headers.
    struct Received {
        events: Arc<Mutex<Vec<(HeaderMap, Bytes)>>>,
        reads: crate::testing::Asked,
    }

    /// The fake add-on of [`crate::testing::fake_addon`], answering every read of live details,
    /// that also takes every event. Returns its URL and what it received.
    async fn fake_addon_taking_events() -> (String, Received) {
        use crate::testing::{Answer, fake_addon_routes, live_details_answer, serve};
        let (app, reads) = fake_addon_routes(|_| Answer::Json(live_details_answer()));
        let events: Arc<Mutex<Vec<(HeaderMap, Bytes)>>> = Arc::default();
        let app = app.route(
            "/events",
            post({
                let events = events.clone();
                move |headers: HeaderMap, body: Bytes| async move {
                    events.lock().unwrap().push((headers, body));
                }
            }),
        );
        (serve(app).await, Received { events, reads })
    }

    /// A URL on a local port nothing listens on.
    async fn closed_url() -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    }

    async fn emit_one(db: &PgPool) {
        let mut tx = db.begin().await.unwrap();
        emit(&mut tx, MESSAGE_RECEIVED, serde_json::json!({}))
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }

    /// Whether `headers` carry the signature of `signed` with `secret`, at their timestamp.
    fn signed_with(headers: &HeaderMap, secret: &str, signed: &[u8]) -> bool {
        let timestamp: u64 = headers[HEADER_TIMESTAMP].to_str().unwrap().parse().unwrap();
        headers[HEADER_SIGNATURE].to_str().unwrap() == signature(secret, timestamp, signed)
    }

    /// An add-on registered at a URL where nothing answers is given its URL: an event that failed
    /// there, and is waiting for its next attempt, goes out to the new URL at once, and the core
    /// reads live details there too.
    #[sqlx::test]
    async fn after_its_url_changes_events_and_reads_go_to_the_new_url(db: PgPool) {
        let wrong = closed_url().await;
        register(&db, "watchtower", &wrong, &[MESSAGE_RECEIVED.into()], &[])
            .await
            .unwrap();
        let customer = crate::testing::customer(&db, "Brightfield").await;
        let asset =
            crate::testing::supplied_asset(&db, customer, "SRV-01", "watchtower", "host-1").await;
        emit_one(&db).await;
        let client = http_client().unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 0);
        assert_eq!(list(&db).await.unwrap()[0].failing, 1);

        let (right, received) = fake_addon_taking_events().await;
        set_url(&db, "watchtower", &format!("{right}/"))
            .await
            .unwrap();
        let shown = &list(&db).await.unwrap()[0];
        assert_eq!(shown.url, right, "kept as add keeps it, without the slash");
        assert_eq!((shown.failing, shown.last_error.as_deref()), (0, None));
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 1);
        assert_eq!(received.events.lock().unwrap().len(), 1);

        let reads = http_client().unwrap();
        let details =
            crate::live_details::of_assets(&db, &reads, &[asset], &crate::clock::Clock::system())
                .await
                .unwrap();
        assert!(details[0].details.is_some(), "{details:?}");
        assert_eq!(received.reads.lock().unwrap()[0].0, "host-1");
    }

    /// The URL is checked as at registration, and an unknown add-on is refused.
    #[sqlx::test]
    async fn a_new_url_is_checked_and_the_addon_must_exist(db: PgPool) {
        register(&db, "watchtower", "http://x.test", &[], &[])
            .await
            .unwrap();
        for url in ["not a url", "ftp://x.test"] {
            assert!(
                matches!(set_url(&db, "watchtower", url).await, Err(Error::Rule(_))),
                "{url}"
            );
        }
        assert_eq!(list(&db).await.unwrap()[0].url, "http://x.test");
        assert!(matches!(
            set_url(&db, "nobody", "http://y.test").await,
            Err(Error::NotFound(_))
        ));
        assert!(matches!(
            new_token(&db, "nobody").await,
            Err(Error::NotFound(_))
        ));
    }

    /// A new token and event secret, issued while the add-on is off as the guides say: the old
    /// token is refused once it is back on and the new one works, and the event that waited,
    /// like the core's reads, is signed with the new event secret.
    #[sqlx::test]
    async fn a_new_token_replaces_the_old_and_a_waiting_event_is_signed_with_the_new_secret(
        db: PgPool,
    ) {
        let (url, received) = fake_addon_taking_events().await;
        let old = register(&db, "watchtower", &url, &[MESSAGE_RECEIVED.into()], &[])
            .await
            .unwrap();
        let customer = crate::testing::customer(&db, "Brightfield").await;
        let asset =
            crate::testing::supplied_asset(&db, customer, "SRV-01", "watchtower", "host-1").await;
        set_enabled(&db, "watchtower", false).await.unwrap();
        emit_one(&db).await;

        let new = new_token(&db, "watchtower").await.unwrap();
        assert_eq!(new.id, old.id);
        assert_ne!(new.token, old.token);
        assert_ne!(new.event_secret, old.event_secret);
        set_enabled(&db, "watchtower", true).await.unwrap();
        assert!(
            caller(&db, &old.token).await.unwrap().is_none(),
            "old token"
        );
        assert_eq!(
            caller(&db, &new.token).await.unwrap().map(|c| c.name),
            Some("watchtower".to_owned())
        );

        let client = http_client().unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 1);
        let (headers, body) = received.events.lock().unwrap().pop().unwrap();
        assert!(signed_with(&headers, &new.event_secret, &body));
        assert!(!signed_with(&headers, &old.event_secret, &body));

        let reads = http_client().unwrap();
        crate::live_details::of_assets(&db, &reads, &[asset], &crate::clock::Clock::system())
            .await
            .unwrap();
        let (_, headers) = received.reads.lock().unwrap().pop().unwrap();
        assert!(signed_with(
            &headers,
            &new.event_secret,
            b"GET /assets/host-1"
        ));
    }

    /// An event whose delivery failed before the new token, as deliveries fail while the add-on
    /// checks them against a secret that is not the core's, goes out at once after it, without
    /// waiting out its delay.
    #[sqlx::test]
    async fn a_new_token_retries_the_undelivered_events_at_once(db: PgPool) {
        let wrong = closed_url().await;
        register(&db, "watchtower", &wrong, &[MESSAGE_RECEIVED.into()], &[])
            .await
            .unwrap();
        emit_one(&db).await;
        let client = http_client().unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 0);
        let (url, received) = fake_addon_taking_events().await;
        // The add-on answers from now on; the URL is changed without set_url, which would retry
        // the event itself.
        sqlx::query("UPDATE addons SET url = $1")
            .bind(&url)
            .execute(&db)
            .await
            .unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 0, "its delay");

        let new = new_token(&db, "watchtower").await.unwrap();
        assert_eq!(deliver_due(&db, &client).await.unwrap(), 1);
        let (headers, body) = received.events.lock().unwrap().pop().unwrap();
        assert!(signed_with(&headers, &new.event_secret, &body));
    }
}
