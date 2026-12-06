//! The requesters' portal: signing in with a link sent by e-mail to one of their addresses, and
//! the sessions requesters sign in to, apart from the agents' (docs/domain-rules.md, "Portal";
//! ADR 0017). A requester's session follows the agents' limits (ADR 0013).

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{Activity, Remaining, SessionLimits, token_hash};
use crate::error::Result;
use crate::outbound::Sender;

/// Name of the cookie that carries a requester's session token: apart from the agents' one, so
/// that a person who is both signs in to each separately.
pub const SESSION_COOKIE: &str = "hd_portal_session";

/// The only path the browser sends the requester's session cookie to: the portal's API, never the
/// agents'.
pub const API_PATH: &str = "/api/portal";

/// How long a sign-in link works after it was asked for.
pub const LINK_LIFETIME: Duration = Duration::minutes(15);

/// The languages the portal speaks to requesters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "lowercase")]
#[sqlx(type_name = "text", rename_all = "lowercase")]
pub enum Language {
    En,
    It,
}

/// What sign-in links need: the portal's address, under the help desk's public address
/// (HD_PUBLIC_URL), which the links lead to, and the help desk's own address, which they are sent
/// from. Built only from the deployment's settings, never from a request, so that nobody can have
/// a link sent that leads elsewhere.
#[derive(Debug, Clone)]
pub struct LinkSender {
    portal: String,
    sender: Sender,
}

impl LinkSender {
    pub fn new(public_url: &str, sender: Sender) -> LinkSender {
        LinkSender {
            portal: format!("{}/portal/", public_url.trim_end_matches('/')),
            sender,
        }
    }

    /// The link with the token, in the part of the address after `#`, which the browser keeps to
    /// itself: neither the core nor a proxy before it sees it in a request's address, nor logs it.
    fn link(&self, token: &LinkToken) -> String {
        format!("{}#/sign-in/{}", self.portal, token.0)
    }
}

/// The token of a sign-in link. It is in the e-mail only: the core keeps its hash, and the e-mail
/// in its queue only until it is sent. Never shown nor logged.
struct LinkToken(String);

impl std::fmt::Debug for LinkToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinkToken(***)")
    }
}

/// Sends a link to sign in to the portal to `address`, already clean, when it is an address of a
/// requester who has not departed, of a customer not offboarded; any other address gets nothing.
/// The link works once, for [`LINK_LIFETIME`] from `now`. The e-mail is written in the requester's
/// portal language, or before their first sign-in in `language`, the page's, and queued for the
/// loop that delivers the outbox.
pub async fn send_link(
    db: &PgPool,
    links: &LinkSender,
    address: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<()> {
    let mut tx = db.begin().await?;
    let requester: Option<(Uuid, Option<String>, Option<Language>)> = sqlx::query_as(
        "SELECT r.id, r.name, r.portal_language
         FROM requester_addresses a
         JOIN requesters r ON r.id = a.requester_id
         JOIN customers c ON c.id = r.customer_id
         WHERE a.address = $1 AND r.departed_at IS NULL AND c.offboarded_at IS NULL",
    )
    .bind(address)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((requester, name, portal_language)) = requester else {
        return Ok(());
    };
    let token = LinkToken(crate::agents::generate_password());
    let hash = token_hash(&token.0);
    sqlx::query(
        "INSERT INTO portal_sign_in_links (token_hash, requester_id, address, created_at, ends_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&hash)
    .bind(requester)
    .bind(address)
    .bind(now)
    .bind(now + LINK_LIFETIME)
    .execute(&mut *tx)
    .await?;
    let (subject, body) = link_mail(
        portal_language.unwrap_or(language),
        name.as_deref(),
        &links.sender.name,
        &links.link(&token),
    );
    sqlx::query(
        "INSERT INTO portal_sign_in_mail
             (link_token_hash, from_address, from_name, to_address, subject, body_text, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&hash)
    .bind(&links.sender.address)
    .bind(&links.sender.name)
    .bind(address)
    .bind(subject)
    .bind(body)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The subject and text of the e-mail with a sign-in link, in `language`, to the requester called
/// `name`, from the help desk whose sender is called `help_desk`.
fn link_mail(
    language: Language,
    name: Option<&str>,
    help_desk: &str,
    link: &str,
) -> (String, String) {
    let minutes = LINK_LIFETIME.whole_minutes();
    let name = name.map(str::trim).filter(|n| !n.is_empty());
    let help_desk = help_desk.trim();
    match language {
        Language::En => {
            let portal = if help_desk.is_empty() {
                "the portal".to_owned()
            } else {
                format!("the {help_desk} portal")
            };
            let greeting = name.map_or_else(|| "Hello,".to_owned(), |n| format!("Hello {n},"));
            (
                format!("Your link to sign in to {portal}"),
                format!(
                    "{greeting}\n\nto sign in to {portal}, open this link:\n\n{link}\n\n\
                     It works once, within {minutes} minutes. If you did not ask for it, ignore \
                     this e-mail: without the link nobody signs in as you.\n"
                ),
            )
        }
        Language::It => {
            let portal = if help_desk.is_empty() {
                "al portale".to_owned()
            } else {
                format!("al portale {help_desk}")
            };
            let greeting = name.map_or_else(|| "Ciao,".to_owned(), |n| format!("Ciao {n},"));
            (
                format!("Il tuo link per accedere {portal}"),
                format!(
                    "{greeting}\n\nper accedere {portal}, apri questo link:\n\n{link}\n\n\
                     Funziona una volta sola, entro {minutes} minuti. Se non l'hai chiesto tu, \
                     ignora questa e-mail: senza il link nessuno accede al tuo posto.\n"
                ),
            )
        }
    }
}

/// Signs in with the token of a sign-in link, at `now`: opens a session for the requester the link
/// leads to, with the address it was sent to, and returns the session's token. The link is used
/// up whatever the outcome. None for a token of no link, of one already followed or ended, or of
/// one whose requester has since departed or lost that address, or whose customer was offboarded.
/// A requester without a portal language yet gets `language`, their browser's.
pub async fn follow_link(
    db: &PgPool,
    token: &str,
    language: Language,
    now: OffsetDateTime,
) -> Result<Option<String>> {
    let mut tx = db.begin().await?;
    let link: Option<(Uuid, String, OffsetDateTime)> = sqlx::query_as(
        "DELETE FROM portal_sign_in_links WHERE token_hash = $1
         RETURNING requester_id, address, ends_at",
    )
    .bind(token_hash(token))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((requester, address)) = link
        .filter(|(_, _, ends_at)| *ends_at > now)
        .map(|(requester, address, _)| (requester, address))
    else {
        tx.commit().await?;
        return Ok(None);
    };
    // Locks the requester, so that one departing at the same time is seen.
    let may_enter = sqlx::query(
        "UPDATE requesters r SET portal_language = coalesce(r.portal_language, $3)
         FROM customers c
         WHERE r.id = $1 AND c.id = r.customer_id
           AND r.departed_at IS NULL AND c.offboarded_at IS NULL
           AND EXISTS (SELECT 1 FROM requester_addresses a
                       WHERE a.address = $2 AND a.requester_id = r.id)",
    )
    .bind(requester)
    .bind(&address)
    .bind(language)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !may_enter {
        tx.commit().await?;
        return Ok(None);
    }
    let session = open_session(&mut *tx, requester, &address, now).await?;
    tx.commit().await?;
    Ok(Some(session))
}

/// Opens a session at `now` for the requester, signed in with `address`. Returns its token.
pub(crate) async fn open_session(
    db: impl sqlx::PgExecutor<'_>,
    requester: Uuid,
    address: &str,
    now: OffsetDateTime,
) -> Result<String> {
    let token = crate::agents::generate_password();
    sqlx::query(
        "INSERT INTO requester_sessions
             (token_hash, requester_id, address, created_at, last_active_at)
         VALUES ($1, $2, $3, $4, $4)",
    )
    .bind(token_hash(&token))
    .bind(requester)
    .bind(address)
    .bind(now)
    .execute(db)
    .await?;
    Ok(token)
}

/// A requester signed in to the portal, as of the request.
#[derive(Debug, Clone)]
pub struct SignedInRequester {
    pub id: Uuid,
    pub name: Option<String>,
    /// The address they signed in with.
    pub address: String,
    /// Their customer's name.
    pub customer: String,
    /// The portal's language they chose, or their browser's at their first sign-in.
    pub language: Option<Language>,
    /// How long the session has left.
    pub time_left: Remaining,
}

/// The requester a session token belongs to, if the session is live. A request of the requester's
/// (`Activity::Person`) starts the time without activity again.
pub async fn requester_for(
    db: &PgPool,
    token: &str,
    limits: &SessionLimits,
    activity: Activity,
) -> Result<Option<SignedInRequester>> {
    let now = limits.now();
    let (opened_since, active_since) = limits.live_since(now);
    type Row = (
        Uuid,
        Option<String>,
        String,
        String,
        Option<Language>,
        OffsetDateTime,
        OffsetDateTime,
    );
    // The update and the read see the session as it was: the read gives the time of the last
    // activity before this one.
    let row: Option<Row> = sqlx::query_as(
        "WITH active AS (
             UPDATE requester_sessions SET last_active_at = greatest(last_active_at, $2)
             WHERE token_hash = $1 AND $5 AND created_at > $3 AND last_active_at > $4
         )
         SELECT r.id, r.name, s.address, c.name, r.portal_language, s.created_at,
                s.last_active_at
         FROM requester_sessions s
         JOIN requesters r ON r.id = s.requester_id
         JOIN customers c ON c.id = r.customer_id
         WHERE s.token_hash = $1 AND s.created_at > $3 AND s.last_active_at > $4",
    )
    .bind(token_hash(token))
    .bind(now)
    .bind(opened_since)
    .bind(active_since)
    .bind(activity == Activity::Person)
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(id, name, address, customer, language, opened_at, last_active_at)| {
            let last_active_at = match activity {
                Activity::Person => last_active_at.max(now),
                Activity::OwnRefresh => last_active_at,
            };
            SignedInRequester {
                id,
                name,
                address,
                customer,
                language,
                time_left: limits.remaining(opened_at, last_active_at, now),
            }
        },
    ))
}

/// Ends the session, if there is one with that token.
pub async fn sign_out(db: &PgPool, token: &str) -> Result<()> {
    sqlx::query("DELETE FROM requester_sessions WHERE token_hash = $1")
        .bind(token_hash(token))
        .execute(db)
        .await?;
    Ok(())
}

/// Keeps the language the requester chose for the portal.
pub async fn choose_language(db: &PgPool, requester: Uuid, language: Language) -> Result<()> {
    sqlx::query("UPDATE requesters SET portal_language = $2 WHERE id = $1")
        .bind(requester)
        .bind(language)
        .execute(db)
        .await?;
    Ok(())
}

/// Deletes the requesters' sessions that have ended, and the sign-in links that have, with the
/// e-mail that carried one if it is still queued, so that its token in clear goes too. A failure
/// is only logged.
pub async fn forget_ended(db: &PgPool, limits: &SessionLimits) {
    let now = limits.now();
    let (opened_since, active_since) = limits.live_since(now);
    let sessions = sqlx::query(
        "DELETE FROM requester_sessions WHERE token_hash IN (
             SELECT token_hash FROM requester_sessions
             WHERE created_at <= $1 OR last_active_at <= $2
             LIMIT 1000 FOR UPDATE SKIP LOCKED)",
    )
    .bind(opened_since)
    .bind(active_since)
    .execute(db)
    .await;
    if let Err(error) = sessions {
        tracing::warn!(%error, "deleting ended portal sessions");
    }
    let links = sqlx::query(
        "DELETE FROM portal_sign_in_links WHERE token_hash IN (
             SELECT token_hash FROM portal_sign_in_links WHERE ends_at <= $1
             LIMIT 1000 FOR UPDATE SKIP LOCKED)",
    )
    .bind(now)
    .execute(db)
    .await;
    if let Err(error) = links {
        tracing::warn!(%error, "deleting ended sign-in links");
    }
}

/// Deletes what has ended, again and again, `every` so often.
pub async fn forget_ended_every(db: PgPool, limits: SessionLimits, every: std::time::Duration) {
    loop {
        forget_ended(&db, &limits).await;
        tokio::time::sleep(every).await;
    }
}
