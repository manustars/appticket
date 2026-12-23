//! Remote access (docs/domain-rules.md, "Add-ons"; ADR 0014): an add-on that offers it opens one
//! view of an asset for an agent through a link that ends after a while, made at each opening;
//! the help desk decides who may open it and records every remote session and refused attempt.
//!
//! The link is passed to the agent's browser and to nothing else: it is never stored, logged nor
//! put in an error, since whoever holds it reaches the device until it ends.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::addons::{NotWebUrl, ToAsk, read_answer, send, web_url};
use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::error::{Error, Result};
use crate::live_details::MAX_URL;
use crate::roles::{Grant, Permission};

/// How long the core waits for an add-on's link: making one asks the add-on's own system.
pub const LINK_TIMEOUT: Duration = Duration::from_secs(10);
/// The most an add-on's answer to a request for a link may weigh.
pub const MAX_ANSWER_BYTES: usize = 16 * 1024;
/// The longest identifier an add-on gives a remote session, in characters.
pub const MAX_SESSION_ID: usize = 255;
/// The latest a link may end after the add-on gives it: the longest a remote session lasts, 480
/// minutes (ADR 0014), and five more for the clocks of the core and the add-on to differ.
pub const LONGEST_LINK: time::Duration = time::Duration::minutes(485);
/// How long after an attempt is recorded its outcome is still waited for: the add-on is asked
/// right after, for at most [`LINK_TIMEOUT`], and the rest is time for recording the outcome.
const UNANSWERED_AFTER: time::Duration =
    time::Duration::seconds(LINK_TIMEOUT.as_secs() as i64 + 50);

/// What of a device remote access opens.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema, sqlx::Type,
)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum View {
    Desktop,
    Terminal,
    Files,
}

impl View {
    pub const ALL: [View; 3] = [View::Desktop, View::Terminal, View::Files];

    pub fn as_str(self) -> &'static str {
        match self {
            View::Desktop => "desktop",
            View::Terminal => "terminal",
            View::Files => "files",
        }
    }
}

/// Why an attempt to open remote access was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Refusal {
    /// The agent's role does not allow controlling assets remotely.
    NoPermission,
    /// The asset's customer, or the ticket's, is outside the agent's customer access.
    NoCustomerAccess,
    AssetRetired,
    CustomerOffboarded,
    AddonSwitchedOff,
    /// The add-on did not give the asset's live details in time, or gave something else.
    AddonUnavailable,
    /// The add-on offers no remote access to the asset, or not that view, or is not one that
    /// reaches the asset.
    NotOffered,
    /// The ticket it was to be opened from does not link the asset.
    NotOnTicket,
    /// The add-on says the device cannot be reached now.
    DeviceOffline,
    /// The add-on says its account in its system lacks the rights to open it.
    AddonNoRights,
    /// The add-on failed to give a link: it did not answer in time, answered an error or
    /// something that is not a link.
    AddonError,
    /// The add-on was asked for a link longer ago than it is waited for, and the outcome was
    /// never recorded, as when the core stopped meanwhile. Never stored: read so.
    Unanswered,
}

/// How a remote session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum EndedBy {
    /// The add-on said the session ended.
    Addon,
    /// The add-on did not say so before the link's end, which ended it.
    LinkEnd,
}

/// The most remote sessions and refused attempts Administration lists at once, the most recent.
pub const MAX_LISTED: i64 = 500;

/// A remote session or a refused attempt, as Administration lists it. It holds no link.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct RemoteSession {
    pub id: Uuid,
    pub agent_id: Uuid,
    pub agent_name: String,
    pub asset_id: Uuid,
    pub asset_name: String,
    /// The asset's customer when it was opened.
    pub customer_id: Uuid,
    pub customer_name: String,
    pub view: View,
    /// The add-on asked; null when the add-on named does not reach the asset.
    pub addon: Option<String>,
    /// The display name the add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// The ticket it was opened from.
    pub ticket_number: Option<i64>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    /// Why it was refused; null for a remote session that opened, or is being opened.
    pub refused: Option<Refusal>,
    /// The add-on's identifier for the session, as its system's log names it (with MeshCentral,
    /// the share); null unless it opened, or was refused as the add-on's failure after the add-on
    /// made a link the core did not hand over.
    pub addon_session_id: Option<String>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub link_ends_at: Option<OffsetDateTime>,
    /// When it ended; null while it lasts.
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub ended_by: Option<EndedBy>,
}

/// What Administration narrows the record to; every part is optional.
#[derive(Debug, Default)]
pub struct Filter {
    pub agent: Option<Uuid>,
    pub customer: Option<Uuid>,
    pub asset: Option<Uuid>,
    /// Started at or after.
    pub from: Option<OffsetDateTime>,
    /// Started before.
    pub to: Option<OffsetDateTime>,
}

/// The columns of a remote session as it reads now: a session the add-on did not say ended has
/// ended at the link's end once that is past, and an attempt whose outcome was never recorded
/// reads as unanswered once it is no longer waited for. `$now` is the parameter that holds the
/// time now, and `$waited` the one before which an outcome is no longer waited for.
/// `$ticket_number` is what reads as the number of the ticket it was opened from, `t.number` for
/// any ticket: a reader that may not see every ticket passes one that leaves out the others, and
/// no other column holds the number.
macro_rules! remote_session_columns {
    ($now:literal, $waited:literal, $ticket_number:literal) => {
        concat!(
            "r.id, r.agent_id, ag.name AS agent_name, r.asset_id, a.name AS asset_name,
             r.customer_id, c.name AS customer_name, r.view, r.addon, ",
            crate::addons::display_name_of!("r.addon"),
            " AS addon_display_name, ",
            $ticket_number,
            " AS ticket_number,
             r.started_at,
             CASE WHEN r.refused IS NOT NULL THEN r.refused
                  WHEN r.link_ends_at IS NULL AND r.started_at < ",
            $waited,
            " THEN 'unanswered' END AS refused,
             r.addon_session_id, r.link_ends_at,
             coalesce(r.ended_at, CASE WHEN r.link_ends_at <= ",
            $now,
            " THEN r.link_ends_at END) AS ended_at,
             CASE WHEN r.ended_at IS NOT NULL THEN 'addon'
                  WHEN r.link_ends_at <= ",
            $now,
            " THEN 'link_end' END AS ended_by
             FROM remote_sessions r
             JOIN agents ag ON ag.id = r.agent_id
             JOIN assets a ON a.id = r.asset_id
             JOIN customers c ON c.id = r.customer_id
             LEFT JOIN tickets t ON t.id = r.ticket_id"
        )
    };
}

/// A remote session opened from a ticket, as the ticket's history shows it. It holds no link.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct RemoteSessionEntry {
    pub id: Uuid,
    pub agent_name: String,
    pub asset_id: Uuid,
    pub asset_name: String,
    pub view: View,
    pub addon: String,
    /// The display name the add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub link_ends_at: OffsetDateTime,
    /// When it ended; null while it lasts.
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub ended_by: Option<EndedBy>,
}

/// The remote sessions opened from the ticket, those of the customers within `access`: refused
/// attempts are on the asset's page and in Administration only. They read as they are at `now`.
pub async fn of_ticket(
    db: &PgPool,
    ticket: Uuid,
    access: &CustomerAccess,
    now: OffsetDateTime,
) -> Result<Vec<RemoteSessionEntry>> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        remote_session_columns!("$3", "$4", "t.number"),
        " WHERE r.ticket_id = $1 AND r.link_ends_at IS NOT NULL
            AND ($2::uuid[] IS NULL OR r.customer_id = ANY($2))
          ORDER BY r.started_at"
    ))
    .bind(ticket)
    .bind(access.narrowing())
    .bind(now)
    .bind(now - UNANSWERED_AFTER)
    .fetch_all(db)
    .await?)
}

/// How many remote sessions and refused attempts an asset's page reads at once.
pub const PAGE: usize = 20;

/// A remote session or a refused attempt, as the asset's page lists it: not the add-on's
/// identifier for it, which matches it to the add-on's own log in Administration. It holds no
/// link.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AssetRemoteSession {
    pub id: Uuid,
    pub agent_name: String,
    pub view: View,
    /// The add-on asked; null when the add-on named does not reach the asset.
    pub addon: Option<String>,
    /// The display name the add-on gave, if any: agents read it in place of its name.
    pub addon_display_name: Option<String>,
    /// The ticket it was opened from, when that ticket's customer is within the agent's customer
    /// access: null as well for one outside it, such as a ticket moved since to another customer.
    pub ticket_number: Option<i64>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
    /// Why it was refused; null for a remote session that opened, or is being opened.
    pub refused: Option<Refusal>,
    #[serde(with = "time::serde::rfc3339::option")]
    pub link_ends_at: Option<OffsetDateTime>,
    /// When it ended; null while it lasts.
    #[serde(with = "time::serde::rfc3339::option")]
    pub ended_at: Option<OffsetDateTime>,
    pub ended_by: Option<EndedBy>,
}

/// A page of an asset's remote sessions and refused attempts, the most recent first.
#[derive(Serialize, ToSchema)]
pub struct AssetRemoteSessions {
    /// At most 20.
    pub remote_sessions: Vec<AssetRemoteSession>,
    /// What to read the next 20 with, as `before`; null when there are no older ones.
    pub next: Option<String>,
}

/// Where a page of an asset's remote sessions ends: the start and the id of its last entry, the
/// id telling apart those that started at the same time, so that the pages neither repeat nor
/// skip any while new ones are recorded. Written as the start in microseconds since 1970, the
/// database's precision, and the id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Before {
    started_at: OffsetDateTime,
    id: Uuid,
}

impl Before {
    fn after(entry: &AssetRemoteSession) -> Before {
        Before {
            started_at: entry.started_at,
            id: entry.id,
        }
    }
}

impl std::fmt::Display for Before {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let micros = self.started_at.unix_timestamp_nanos() / 1000;
        write!(f, "{micros}_{}", self.id)
    }
}

impl std::str::FromStr for Before {
    type Err = ();

    fn from_str(written: &str) -> std::result::Result<Before, ()> {
        let (micros, id) = written.split_once('_').ok_or(())?;
        // Never before 1970, which no session started before, and which keeps the time within
        // what the database stores: one thousands of years back would fail there.
        let nanos = micros
            .parse::<i128>()
            .ok()
            .filter(|micros| *micros >= 0)
            .and_then(|micros| micros.checked_mul(1000))
            .ok_or(())?;
        Ok(Before {
            started_at: OffsetDateTime::from_unix_timestamp_nanos(nanos).map_err(|_| ())?,
            id: id.parse().map_err(|_| ())?,
        })
    }
}

/// The asset's remote sessions and refused attempts, the most recent first, [`PAGE`] at a time:
/// those before `before`, the end of the page read last, when given. They read as they are at
/// `now`. An asset of a customer outside `access` is not found, as one that does not exist.
pub async fn of_asset(
    db: &PgPool,
    asset: Uuid,
    access: &CustomerAccess,
    before: Option<Before>,
    now: OffsetDateTime,
) -> Result<AssetRemoteSessions> {
    let customer: Uuid = sqlx::query_scalar("SELECT customer_id FROM assets WHERE id = $1")
        .bind(asset)
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("asset"))?;
    access.require_customer(customer, "asset")?;
    // One more than a page, to tell whether there are older ones.
    // The ticket's number only within the access: no column holds it otherwise.
    let mut remote_sessions: Vec<AssetRemoteSession> = sqlx::query_as(concat!(
        "SELECT ",
        remote_session_columns!(
            "$6",
            "$7",
            "CASE WHEN $2::uuid[] IS NULL OR t.customer_id = ANY($2) THEN t.number END"
        ),
        " WHERE r.asset_id = $1
           AND ($3::timestamptz IS NULL OR (r.started_at, r.id) < ($3, $4::uuid))
         ORDER BY r.started_at DESC, r.id DESC
         LIMIT $5"
    ))
    .bind(asset)
    .bind(access.narrowing())
    .bind(before.map(|b| b.started_at))
    .bind(before.map(|b| b.id))
    .bind(PAGE as i64 + 1)
    .bind(now)
    .bind(now - UNANSWERED_AFTER)
    .fetch_all(db)
    .await?;
    let next = if remote_sessions.len() > PAGE {
        remote_sessions.truncate(PAGE);
        remote_sessions
            .last()
            .map(|last| Before::after(last).to_string())
    } else {
        None
    };
    Ok(AssetRemoteSessions {
        remote_sessions,
        next,
    })
}

/// The record, the most recent first, at most [`MAX_LISTED`], as it is at `now`.
pub async fn list(db: &PgPool, filter: &Filter, now: OffsetDateTime) -> Result<Vec<RemoteSession>> {
    Ok(sqlx::query_as(concat!(
        "SELECT ",
        remote_session_columns!("$7", "$8", "t.number"),
        " WHERE ($1::uuid IS NULL OR r.agent_id = $1)
            AND ($2::uuid IS NULL OR r.customer_id = $2)
            AND ($3::uuid IS NULL OR r.asset_id = $3)
            AND ($4::timestamptz IS NULL OR r.started_at >= $4)
            AND ($5::timestamptz IS NULL OR r.started_at < $5)
          ORDER BY r.started_at DESC, r.id
          LIMIT $6"
    ))
    .bind(filter.agent)
    .bind(filter.customer)
    .bind(filter.asset)
    .bind(filter.from)
    .bind(filter.to)
    .bind(MAX_LISTED)
    .bind(now)
    .bind(now - UNANSWERED_AFTER)
    .fetch_all(db)
    .await?)
}

/// An agent's request to open remote access.
pub struct Opening<'a> {
    pub agent: Uuid,
    /// The agent's name, which the add-on shows in its system as the session's label.
    pub agent_name: &'a str,
    pub grant: &'a Grant,
    pub access: &'a CustomerAccess,
    pub asset: Uuid,
    /// The add-on to open it through: the asset's source or an add-on linked to it.
    pub addon: &'a str,
    pub view: View,
    /// The ticket it is opened from, which links the asset.
    pub ticket: Option<i64>,
    /// The time the attempt is recorded and the link's end is checked by.
    pub clock: &'a Clock,
}

/// A link to a view of an asset, for the agent's browser only. Not `Debug`, so that it does not
/// reach the log by mistake.
pub struct Link {
    pub url: String,
    pub ends_at: OffsetDateTime,
}

/// What the core knows of the asset an opening is for, and of the ticket it names.
#[derive(sqlx::FromRow)]
struct Target {
    name: String,
    customer_id: Uuid,
    retired: bool,
    offboarded: bool,
    /// Whether the add-on named is the asset's source or linked to it.
    reached: bool,
    /// The ticket named, when it exists.
    ticket_id: Option<Uuid>,
    ticket_customer: Option<Uuid>,
    /// Whether the ticket named links the asset.
    on_ticket: bool,
}

/// Opens remote access as `opening` asks: checks the agent's permission and customer access, that
/// the asset is active, that its add-on is switched on and offers the view on a device it can
/// reach now, records the remote session and asks the add-on for the link. Every refusal of an
/// asset that exists is recorded with its reason, and so is one by the add-on; a ticket that does
/// not exist is not found, unrecorded.
pub async fn open(db: &PgPool, client: &reqwest::Client, opening: &Opening<'_>) -> Result<Link> {
    let target: Option<Target> = sqlx::query_as(
        "SELECT a.name, a.customer_id, a.retired_at IS NOT NULL AS retired,
                c.offboarded_at IS NOT NULL AS offboarded,
                coalesce(a.source_addon = $2 AND a.source_ref IS NOT NULL, false)
                OR EXISTS (SELECT 1 FROM asset_linked_addons l
                           WHERE l.asset_id = a.id AND l.addon = $2) AS reached,
                t.id AS ticket_id, t.customer_id AS ticket_customer,
                EXISTS (SELECT 1 FROM ticket_assets ta
                        WHERE ta.ticket_id = t.id AND ta.asset_id = a.id) AS on_ticket
         FROM assets a
         JOIN customers c ON c.id = a.customer_id
         LEFT JOIN tickets t ON t.number = $3
         WHERE a.id = $1",
    )
    .bind(opening.asset)
    .bind(opening.addon)
    .bind(opening.ticket)
    .fetch_optional(db)
    .await?;
    // Before anything else: the permission is the first thing an agent without it is told.
    if let Err(refused) = opening.grant.require(Permission::ControlAssetsRemotely) {
        if let Some(target) = &target {
            record(db, opening, target, Some(Refusal::NoPermission)).await?;
        }
        return Err(refused);
    }
    let target = target.ok_or(Error::NotFound("asset"))?;
    if !opening.access.includes(target.customer_id) {
        record(db, opening, &target, Some(Refusal::NoCustomerAccess)).await?;
        return Err(Error::NotFound("asset"));
    }
    if opening.ticket.is_some() {
        let Some(customer) = target.ticket_customer else {
            return Err(Error::NotFound("ticket"));
        };
        if !opening.access.includes(customer) {
            record(db, opening, &target, Some(Refusal::NoCustomerAccess)).await?;
            return Err(Error::NotFound("ticket"));
        }
    }
    let asset = target.name.as_str();
    let addon = opening.addon;
    let refuse = async |refusal: Refusal, why: String| -> Result<Link> {
        record(db, opening, &target, Some(refusal)).await?;
        Err(Error::Rule(why))
    };
    if let Some(number) = opening.ticket
        && !target.on_ticket
    {
        return refuse(
            Refusal::NotOnTicket,
            format!("ticket #{number} does not refer to the asset {asset}"),
        )
        .await;
    }
    if !target.reached {
        // Recorded without the add-on, which does not reach the asset.
        return refuse(
            Refusal::NotOffered,
            format!("the asset {asset} is not reached through an add-on called {addon}"),
        )
        .await;
    }
    if target.retired {
        return refuse(
            Refusal::AssetRetired,
            format!("the asset {asset} is retired"),
        )
        .await;
    }
    if target.offboarded {
        return refuse(
            Refusal::CustomerOffboarded,
            format!("the customer of {asset} is offboarded"),
        )
        .await;
    }
    let to_ask = crate::live_details::addons_to_ask(db, &[opening.asset])
        .await?
        .into_iter()
        .find(|one| one.addon == addon);
    let Some(to_ask) = to_ask else {
        // Retired, offboarded or unlinked since it was read.
        return refuse(Refusal::NotOffered, not_offered(addon, opening.view, asset)).await;
    };
    // Agents read the add-on by the display name it gave, if any.
    let shown = crate::addons::shown_name(addon, to_ask.display_name.as_deref()).to_owned();
    if !to_ask.enabled {
        return refuse(
            Refusal::AddonSwitchedOff,
            format!("the add-on {shown} is switched off"),
        )
        .await;
    }
    // What the add-on offers now, as agents saw it in its live details.
    let deadline = tokio::time::Instant::now() + crate::live_details::TIMEOUT;
    let Some(details) = crate::live_details::read(client, &to_ask, deadline).await else {
        return refuse(
            Refusal::AddonUnavailable,
            format!(
                "the add-on {shown} did not say what it offers on {asset}: try again in a moment"
            ),
        )
        .await;
    };
    match details.remote_access {
        Some(offered) if offered.views.contains(&opening.view) => {
            if !offered.online {
                return refuse(Refusal::DeviceOffline, offline(asset)).await;
            }
        }
        _ => {
            return refuse(
                Refusal::NotOffered,
                not_offered(&shown, opening.view, asset),
            )
            .await;
        }
    }

    // Recorded before the add-on is asked: a session the agent may open is never left out.
    let id = record(db, opening, &target, None).await?;
    let answered = match ask(client, &to_ask, opening.view, opening.agent_name).await {
        Ok(answered) => answered,
        Err(why) => {
            tracing::warn!(addon, asset = %opening.asset, why = format!("{why:#}"),
                "remote access not opened");
            Answered::Refused(Refusal::AddonError)
        }
    };
    // The add-on's identifier stays on an attempt refused after the add-on made a link, so that
    // the share in its system is matched to the attempt.
    let (refusal, made) = match answered {
        Answered::Unusable { session_id, why } => {
            tracing::warn!(addon, asset = %opening.asset, session_id, why,
                "remote access not opened");
            (Refusal::AddonError, Some(session_id))
        }
        Answered::Link(link, session_id) => {
            let now = opening.clock.now();
            if link.ends_at <= now || link.ends_at > now + LONGEST_LINK {
                tracing::warn!(addon, asset = %opening.asset, session_id, ends_at = %link.ends_at,
                    "remote access not opened: the link ends in the past or more than {} minutes \
                     from now", LONGEST_LINK.whole_minutes());
                (Refusal::AddonError, Some(session_id))
            } else if complete(db, id, &session_id, link.ends_at).await? {
                return Ok(link);
            } else {
                tracing::warn!(addon, asset = %opening.asset, session_id,
                    "remote access not opened: the add-on gave an identifier it gave another \
                     session or attempt");
                (Refusal::AddonError, None)
            }
        }
        Answered::Refused(refusal) => (refusal, None),
    };
    refuse_recorded(db, id, refusal, made.as_deref()).await?;
    Err(Error::Rule(match refusal {
        Refusal::DeviceOffline => offline(asset),
        Refusal::NotOffered => not_offered(&shown, opening.view, asset),
        Refusal::AddonNoRights => format!(
            "the add-on {shown} has no rights to open remote access to {asset} in its system: \
             those who manage it there can give them"
        ),
        _ => format!(
            "the add-on {shown} could not open remote access to {asset}: the core's log says why"
        ),
    }))
}

fn offline(asset: &str) -> String {
    format!("the asset {asset} is offline: try again once it is back")
}

fn not_offered(addon: &str, view: View, asset: &str) -> String {
    format!("the add-on {addon} offers no {} on {asset}", view.as_str())
}

/// Records an attempt, refused with `refused` or about to be asked for a link.
async fn record(
    db: &PgPool,
    opening: &Opening<'_>,
    target: &Target,
    refused: Option<Refusal>,
) -> Result<Uuid> {
    let id = Uuid::new_v4();
    let mut tx = db.begin().await?;
    // The record refers to the customer and the asset: the customer is taken first, as by the
    // changes that take both, such as linking the asset into another by hand, so that one under way
    // never waits for this record while it waits for that change.
    sqlx::query("SELECT 1 FROM customers WHERE id = $1 FOR KEY SHARE")
        .bind(target.customer_id)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO remote_sessions
             (id, agent_id, asset_id, customer_id, view, addon, ticket_id, refused, started_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(opening.agent)
    .bind(opening.asset)
    .bind(target.customer_id)
    .bind(opening.view)
    .bind(target.reached.then_some(opening.addon))
    .bind(target.ticket_id)
    .bind(refused)
    .bind(opening.clock.now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(id)
}

/// Completes the record with the link's end and the add-on's identifier for the session; false,
/// changing nothing, when the add-on gave that identifier to another session or attempt.
async fn complete(
    db: &PgPool,
    id: Uuid,
    session_id: &str,
    ends_at: OffsetDateTime,
) -> Result<bool> {
    let completed = sqlx::query(
        "UPDATE remote_sessions SET addon_session_id = $2, link_ends_at = $3 WHERE id = $1",
    )
    .bind(id)
    .bind(session_id)
    .bind(ends_at)
    .execute(db)
    .await;
    match completed {
        Ok(_) => Ok(true),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Completes the record of a session the add-on was asked for as refused, with `refusal` and the
/// add-on's identifier for the link it made, if any; without it when the add-on gave that
/// identifier to another session or attempt.
async fn refuse_recorded(
    db: &PgPool,
    id: Uuid,
    refusal: Refusal,
    session_id: Option<&str>,
) -> Result<()> {
    let refuse = async |session_id: Option<&str>| {
        sqlx::query("UPDATE remote_sessions SET refused = $2, addon_session_id = $3 WHERE id = $1")
            .bind(id)
            .bind(refusal)
            .bind(session_id)
            .execute(db)
            .await
    };
    if let Some(session_id) = session_id {
        match refuse(Some(session_id)).await {
            Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
                tracing::warn!(remote_session = %id, session_id,
                    "the add-on's identifier for the refused link was given before to another \
                     session or attempt: the attempt is recorded without it");
            }
            refused => {
                refused?;
                return Ok(());
            }
        }
    }
    refuse(None).await?;
    Ok(())
}

/// Ends the remote session `addon` knows as `session_id`, as the add-on says it ended: the record
/// ends it now, unless it ended already, by an earlier call or at the link's end, which stays.
/// Not found when the add-on gave no session that identifier, as for a link the core refused.
pub async fn end(db: &PgPool, addon: &str, session_id: &str, now: OffsetDateTime) -> Result<()> {
    let found: bool = sqlx::query_scalar(
        "WITH found AS (
             SELECT id FROM remote_sessions
             WHERE addon = $1 AND addon_session_id = $2 AND link_ends_at IS NOT NULL
         ), ended AS (
             UPDATE remote_sessions r SET ended_at = $3
             FROM found WHERE r.id = found.id AND r.ended_at IS NULL AND r.link_ends_at > $3
         )
         SELECT EXISTS (SELECT 1 FROM found)",
    )
    .bind(addon)
    .bind(session_id.trim())
    .bind(now)
    .fetch_one(db)
    .await?;
    if found {
        Ok(())
    } else {
        Err(Error::NotFound("remote session"))
    }
}

/// What the add-on answered a request for a link.
enum Answered {
    /// The link, with the add-on's identifier for the session.
    Link(Link, String),
    /// A link the agent's browser is not sent to, with the add-on's identifier for it and why.
    /// `why` never quotes the link.
    Unusable {
        session_id: String,
        why: String,
    },
    Refused(Refusal),
}

/// Asks the add-on for a link to `view` of the asset, labelled with the agent's name.
async fn ask(
    client: &reqwest::Client,
    one: &ToAsk,
    view: View,
    agent_name: &str,
) -> anyhow::Result<Answered> {
    let request = serde_json::to_vec(&RemoteAccessLinkRequest {
        view,
        agent_name: agent_name.to_owned(),
    })?;
    let exchange = async {
        let method = reqwest::Method::POST;
        let response = send(client, one, method, Some("remote-access"), Some(request)).await?;
        let status = response.status();
        anyhow::Ok((status, read_answer(response, MAX_ANSWER_BYTES).await?))
    };
    let (status, body) = tokio::time::timeout(LINK_TIMEOUT, exchange)
        .await
        .map_err(|_| anyhow::anyhow!("no answer within {} seconds", LINK_TIMEOUT.as_secs()))??;
    match status {
        reqwest::StatusCode::OK => parse_link(&body).map_err(anyhow::Error::msg),
        reqwest::StatusCode::CONFLICT => parse_refusal(&body).map_err(anyhow::Error::msg),
        other => anyhow::bail!("the add-on answered {other}"),
    }
}

/// The core's request for a link to one view of an asset, as the add-on receives it.
#[derive(Serialize, ToSchema)]
pub struct RemoteAccessLinkRequest {
    pub view: View,
    /// The agent the link is for, to label the session with in the add-on's system.
    pub agent_name: String,
}

/// A link to one view of an asset, as the add-on answers it (200).
#[derive(Deserialize, ToSchema)]
pub struct RemoteAccessLinkAnswer {
    /// An `http` or `https` URL of at most 2000 characters, as written and once percent-encoded,
    /// that opens the view without signing in.
    url: String,
    /// When the link ends, and with it the session (RFC 3339): later than now, and at most 485
    /// minutes from now.
    #[serde(with = "time::serde::rfc3339")]
    ends_at: OffsetDateTime,
    /// The add-on's identifier for the session, at most 255 characters, given to no other
    /// session: the add-on names it when it says that the session ended.
    id: String,
}

/// Why the add-on gives no link (409).
#[derive(Deserialize, ToSchema)]
pub struct RemoteAccessRefused {
    refused: AddonRefusal,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddonRefusal {
    /// The device cannot be reached now.
    Offline,
    /// The add-on's account in its system lacks the rights to open it.
    NoRights,
    /// The add-on no longer offers that view on the asset.
    NotOffered,
}

/// The link out of an add-on's 200, an unusable one with the add-on's identifier for it, or why it
/// is no link. The reasons never quote the link.
fn parse_link(body: &[u8]) -> std::result::Result<Answered, String> {
    let answer: RemoteAccessLinkAnswer = serde_json::from_slice(body).map_err(|e| {
        format!(
            "the answer is not a link with url, ends_at and id (line {}, column {})",
            e.line(),
            e.column()
        )
    })?;
    let id = answer.id.trim();
    if id.is_empty() || id.chars().count() > MAX_SESSION_ID || id.chars().any(char::is_control) {
        return Err(format!(
            "the session's id is empty, longer than {MAX_SESSION_ID} characters or has control \
             characters"
        ));
    }
    let session_id = id.to_owned();
    Ok(match browser_url(&answer.url) {
        Ok(url) => Answered::Link(
            Link {
                url,
                ends_at: answer.ends_at,
            },
            session_id,
        ),
        Err(why) => Answered::Unusable { session_id, why },
    })
}

/// The URL the agents' browser goes to from a window of the help desk, or why it goes to none:
/// nothing but a web page, of at most [`MAX_URL`] characters as the browser gets it, with what
/// needs it percent-encoded. The reasons never quote it.
fn browser_url(given: &str) -> std::result::Result<String, String> {
    let too_long = || format!("the link is longer than {MAX_URL} characters");
    let url: String = match web_url(given, MAX_URL) {
        Ok(url) => url.into(),
        Err(NotWebUrl::TooLong) => return Err(too_long()),
        Err(NotWebUrl::NotUrl | NotWebUrl::NotHttp) => {
            return Err("the link is not an http or https URL".into());
        }
    };
    if url.chars().count() > MAX_URL {
        return Err(too_long());
    }
    Ok(url)
}

/// The refusal out of an add-on's 409, or why it is none.
fn parse_refusal(body: &[u8]) -> std::result::Result<Answered, String> {
    let answer: RemoteAccessRefused = serde_json::from_slice(body).map_err(|_| {
        "the add-on answered 409 without a reason the core knows for refusing".to_owned()
    })?;
    Ok(Answered::Refused(match answer.refused {
        AddonRefusal::Offline => Refusal::DeviceOffline,
        AddonRefusal::NoRights => Refusal::AddonNoRights,
        AddonRefusal::NotOffered => Refusal::NotOffered,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    /// The database keeps the record whatever code writes to it: what is written stays, the
    /// outcome and then the end are written once, and nothing is deleted.
    #[sqlx::test]
    async fn the_database_neither_changes_nor_deletes_the_record(db: PgPool) {
        testing::addon(&db, "meshcentral").await;
        let brightfield = testing::customer(&db, "Brightfield").await;
        let pc = testing::supplied_asset(&db, brightfield, "PC-0042", "meshcentral", "pc").await;
        let agent: Uuid = sqlx::query_scalar(
            "INSERT INTO agents (id, email, name, password_hash, role_id)
             VALUES (gen_random_uuid(), 'marco@northgate.test', 'Marco', 'x',
                     (SELECT id FROM roles WHERE is_administrator))
             RETURNING id",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        let session = |refused: Option<&str>| {
            let db = db.clone();
            let refused = refused.map(str::to_owned);
            async move {
                let id = Uuid::new_v4();
                sqlx::query(
                    "INSERT INTO remote_sessions (id, agent_id, asset_id, customer_id, view, addon,
                                                  refused)
                     VALUES ($1, $2, $3, $4, 'desktop', 'meshcentral', $5)",
                )
                .bind(id)
                .bind(agent)
                .bind(pc)
                .bind(brightfield)
                .bind(refused)
                .execute(&db)
                .await
                .unwrap();
                id
            }
        };
        let change = async |statement: &'static str, id: Uuid| {
            sqlx::query(statement).bind(id).execute(&db).await.is_ok()
        };

        let opened = session(None).await;
        assert!(
            change(
                "UPDATE remote_sessions SET addon_session_id = 'share-1',
                     link_ends_at = now() + interval '1 hour' WHERE id = $1",
                opened
            )
            .await
        );
        assert!(
            change(
                "UPDATE remote_sessions SET ended_at = now() WHERE id = $1",
                opened
            )
            .await
        );
        for statement in [
            "UPDATE remote_sessions SET ended_at = now() + interval '1 minute' WHERE id = $1",
            "UPDATE remote_sessions SET link_ends_at = now() WHERE id = $1",
            "UPDATE remote_sessions SET addon_session_id = 'share-2' WHERE id = $1",
            "UPDATE remote_sessions SET view = 'files' WHERE id = $1",
            "UPDATE remote_sessions SET started_at = now() - interval '1 day' WHERE id = $1",
            "UPDATE remote_sessions SET refused = 'addon_error' WHERE id = $1",
            "DELETE FROM remote_sessions WHERE id = $1",
        ] {
            assert!(!change(statement, opened).await, "{statement}");
        }

        let refused = session(Some("device_offline")).await;
        for statement in [
            "UPDATE remote_sessions SET refused = 'addon_error' WHERE id = $1",
            "UPDATE remote_sessions SET addon_session_id = 'share-3',
                 link_ends_at = now() + interval '1 hour' WHERE id = $1",
            "UPDATE remote_sessions SET addon = NULL WHERE id = $1",
            "DELETE FROM remote_sessions WHERE id = $1",
        ] {
            assert!(!change(statement, refused).await, "{statement}");
        }

        // A link the add-on made but the core refused keeps the add-on's identifier, written with
        // the refusal, and nothing more after it.
        let failed = session(None).await;
        for statement in [
            "UPDATE remote_sessions SET addon_session_id = 'share-4' WHERE id = $1",
            "UPDATE remote_sessions SET refused = 'device_offline', addon_session_id = 'share-4'
                 WHERE id = $1",
        ] {
            assert!(!change(statement, failed).await, "{statement}");
        }
        assert!(
            change(
                "UPDATE remote_sessions SET refused = 'addon_error', addon_session_id = 'share-4'
                     WHERE id = $1",
                failed
            )
            .await
        );
        for statement in [
            "UPDATE remote_sessions SET link_ends_at = now() + interval '1 hour' WHERE id = $1",
            "UPDATE remote_sessions SET addon_session_id = 'share-5' WHERE id = $1",
            "UPDATE remote_sessions SET refused = NULL WHERE id = $1",
            "UPDATE remote_sessions SET ended_at = now() WHERE id = $1",
            "DELETE FROM remote_sessions WHERE id = $1",
        ] {
            assert!(!change(statement, failed).await, "{statement}");
        }
        assert!(
            sqlx::query("TRUNCATE remote_sessions")
                .execute(&db)
                .await
                .is_err()
        );
        let left: i64 = sqlx::query_scalar("SELECT count(*) FROM remote_sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(left, 3);
    }
}
