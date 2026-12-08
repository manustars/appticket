//! Agents' passwords and sessions.

use std::sync::LazyLock;

use anyhow::{anyhow, bail};
use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use crate::clock::Clock;
use crate::customer_access::CustomerAccess;
use crate::roles::Grant;

/// Name of the cookie that carries an agent's session token.
pub const SESSION_COOKIE: &str = "hd_session";

/// How long a session lasts, the same however it was opened (docs/domain-rules.md, "Signing in";
/// ADR 0013): it ends after a time without the agent's activity, and at the latest a time after
/// the sign-in. Both are measured by the clock, and read from the settings at every request.
#[derive(Clone)]
pub struct SessionLimits {
    idle: Duration,
    maximum: Duration,
    clock: Clock,
}

impl SessionLimits {
    /// Sessions that end after `idle_minutes` without activity (HD_SESSION_IDLE_MINUTES, 5 to
    /// 480) and `max_hours` after the sign-in (HD_SESSION_MAX_HOURS, 1 to 24), the first not
    /// more than the second.
    pub fn new(idle_minutes: u32, max_hours: u32) -> anyhow::Result<SessionLimits> {
        if !(5..=480).contains(&idle_minutes) {
            bail!("HD_SESSION_IDLE_MINUTES must be between 5 and 480");
        }
        if !(1..=24).contains(&max_hours) {
            bail!("HD_SESSION_MAX_HOURS must be between 1 and 24");
        }
        if idle_minutes > max_hours * 60 {
            bail!(
                "HD_SESSION_IDLE_MINUTES is {idle_minutes}, more than HD_SESSION_MAX_HOURS \
                 ({max_hours} hours) allows a session to last: set it to {} at most",
                max_hours * 60
            );
        }
        Ok(SessionLimits {
            idle: Duration::minutes(idle_minutes.into()),
            maximum: Duration::hours(max_hours.into()),
            clock: Clock::system(),
        })
    }

    /// The time now, by the clock the limits are measured by.
    pub fn now(&self) -> OffsetDateTime {
        self.clock.now()
    }

    /// The times a session must have opened after and been active after to be live `now`.
    pub(crate) fn live_since(&self, now: OffsetDateTime) -> (OffsetDateTime, OffsetDateTime) {
        (now - self.maximum, now - self.idle)
    }

    /// How long a session opened at `opened_at` and last active at `last_active_at` has left
    /// `now`.
    pub(crate) fn remaining(
        &self,
        opened_at: OffsetDateTime,
        last_active_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> Remaining {
        Remaining {
            inactivity: last_active_at + self.idle - now,
            maximum: opened_at + self.maximum - now,
        }
    }
}

#[cfg(test)]
impl SessionLimits {
    /// The same limits, measured by `clock`.
    pub fn with_clock(self, clock: Clock) -> SessionLimits {
        SessionLimits { clock, ..self }
    }

    /// The limits by default, 60 minutes without activity and 10 hours at most, measured by a
    /// test clock.
    pub fn for_tests() -> SessionLimits {
        SessionLimits::new(60, 10)
            .expect("the limits by default")
            .with_clock(Clock::test())
    }

    pub fn clock(&self) -> &Clock {
        &self.clock
    }
}

/// Whether a request is the activity of the person signed in, an agent or a requester in the
/// portal, or a refresh the UI makes on its own: the latter needs a live session, but does not keep
/// it open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Person,
    OwnRefresh,
}

/// The ID token of a sign-in through an identity provider, the agents' or the requesters', kept
/// with its session to end the provider's session too when the agent or the requester signs out
/// (ADR 0013). It says who they are to the provider, so it is never shown nor logged.
#[derive(Clone, PartialEq, Eq)]
pub struct IdToken(String);

impl IdToken {
    pub fn new(token: String) -> IdToken {
        IdToken(token)
    }

    pub fn secret(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for IdToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("IdToken(***)")
    }
}

/// How a session was opened (docs/domain-rules.md, "Signing in"): an agent's with a local password
/// or through the identity provider, a requester's with an e-mail link or through the identity
/// provider for requesters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenedWith {
    Password,
    EmailLink,
    OpenIdConnect,
}

impl OpenedWith {
    fn as_str(self) -> &'static str {
        match self {
            OpenedWith::Password => "password",
            OpenedWith::EmailLink => "email_link",
            OpenedWith::OpenIdConnect => "openid_connect",
        }
    }
}

/// Whose a session is about to be: an agent's, or a requester's, signed in with an address of
/// theirs.
#[derive(Debug, Clone, Copy)]
pub enum SessionOwner<'a> {
    Agent(Uuid),
    Requester { id: Uuid, address: &'a str },
}

/// Opens a session for `owner` at `now`, keeping the ID token of a sign-in through an identity
/// provider. Returns its token.
pub async fn open_session_of(
    db: impl sqlx::PgExecutor<'_>,
    owner: SessionOwner<'_>,
    opened_with: OpenedWith,
    id_token: Option<&IdToken>,
    now: OffsetDateTime,
) -> sqlx::Result<String> {
    let token = crate::agents::generate_password();
    let (store, id, address) = match owner {
        SessionOwner::Agent(id) => (SessionStore::Agents, id, None),
        SessionOwner::Requester { id, address } => (SessionStore::Requesters, id, Some(address)),
    };
    let mut insert = sqlx::query(store.open_statement())
        .bind(token_hash(&token))
        .bind(id)
        .bind(opened_with.as_str())
        .bind(id_token.map(IdToken::secret))
        .bind(now);
    if let Some(address) = address {
        insert = insert.bind(address);
    }
    insert.execute(db).await?;
    Ok(token)
}

/// Opens a session for the agent at `now`, keeping the ID token of a sign-in through the identity
/// provider. Returns its token.
pub async fn open_session(
    db: impl sqlx::PgExecutor<'_>,
    agent: Uuid,
    opened_with: OpenedWith,
    id_token: Option<&IdToken>,
    now: OffsetDateTime,
) -> anyhow::Result<String> {
    open_session_of(db, SessionOwner::Agent(agent), opened_with, id_token, now)
        .await
        .map_err(crate::local_sign_in::refused_when_off)
}

/// Where sessions are kept: the agents' and the requesters' apart, each opened by its own cookie,
/// both by the same limits (ADR 0013, ADR 0017).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionStore {
    Agents,
    Requesters,
}

impl SessionStore {
    const ALL: [SessionStore; 2] = [SessionStore::Agents, SessionStore::Requesters];

    /// Inserts a session opened at `$5` with its token's hash (`$1`), whose it is (`$2`), how it
    /// was opened (`$3`) and the ID token it keeps (`$4`); a requester's also with the address they
    /// signed in with (`$6`).
    fn open_statement(self) -> &'static str {
        match self {
            SessionStore::Agents => {
                "INSERT INTO agent_sessions
                     (token_hash, agent_id, opened_with, id_token, created_at, last_active_at)
                 VALUES ($1, $2, $3, $4, $5, $5)"
            }
            SessionStore::Requesters => {
                "INSERT INTO requester_sessions
                     (token_hash, requester_id, opened_with, id_token, created_at, last_active_at,
                      address)
                 VALUES ($1, $2, $3, $4, $5, $5, $6)"
            }
        }
    }

    /// Deletes the session with its token's hash (`$1`), returning the ID token it kept if it was
    /// still live (opened after `$2`, active after `$3`).
    fn end_statement(self) -> &'static str {
        match self {
            SessionStore::Agents => {
                "DELETE FROM agent_sessions WHERE token_hash = $1
                 RETURNING CASE WHEN created_at > $2 AND last_active_at > $3 THEN id_token END"
            }
            SessionStore::Requesters => {
                "DELETE FROM requester_sessions WHERE token_hash = $1
                 RETURNING CASE WHEN created_at > $2 AND last_active_at > $3 THEN id_token END"
            }
        }
    }

    /// Reads a session live at `$2` (opened after `$3`, active after `$4`) by its token's hash
    /// (`$1`): whose it is, when it opened and when it was last active before this request, which
    /// it records when `$5` says it is the person's activity. The update and the read see the
    /// session as it was.
    fn live_statement(self) -> &'static str {
        match self {
            SessionStore::Agents => {
                "WITH active AS (
                     UPDATE agent_sessions SET last_active_at = greatest(last_active_at, $2)
                     WHERE token_hash = $1 AND $5 AND created_at > $3 AND last_active_at > $4
                 )
                 SELECT agent_id, created_at, last_active_at FROM agent_sessions
                 WHERE token_hash = $1 AND created_at > $3 AND last_active_at > $4"
            }
            SessionStore::Requesters => {
                "WITH active AS (
                     UPDATE requester_sessions SET last_active_at = greatest(last_active_at, $2)
                     WHERE token_hash = $1 AND $5 AND created_at > $3 AND last_active_at > $4
                 )
                 SELECT requester_id, created_at, last_active_at FROM requester_sessions
                 WHERE token_hash = $1 AND created_at > $3 AND last_active_at > $4"
            }
        }
    }

    /// Deletes up to 1000 sessions ended by `$1` (opened at or before) or `$2` (last active at or
    /// before), without waiting for a row another request holds.
    fn forget_statement(self) -> &'static str {
        match self {
            SessionStore::Agents => {
                "DELETE FROM agent_sessions WHERE token_hash IN (
                     SELECT token_hash FROM agent_sessions
                     WHERE created_at <= $1 OR last_active_at <= $2
                     LIMIT 1000 FOR UPDATE SKIP LOCKED)"
            }
            SessionStore::Requesters => {
                "DELETE FROM requester_sessions WHERE token_hash IN (
                     SELECT token_hash FROM requester_sessions
                     WHERE created_at <= $1 OR last_active_at <= $2
                     LIMIT 1000 FOR UPDATE SKIP LOCKED)"
            }
        }
    }
}

/// A session live as of a request.
#[derive(Debug, Clone, Copy)]
pub struct LiveSession {
    /// The agent or the requester whose session it is.
    pub owner: Uuid,
    pub time_left: Remaining,
}

/// The session a token opens in `store`, if it is live. A request of the person's
/// (`Activity::Person`) starts the time without activity again.
pub async fn live_session(
    db: &PgPool,
    store: SessionStore,
    token: &str,
    limits: &SessionLimits,
    activity: Activity,
) -> sqlx::Result<Option<LiveSession>> {
    let now = limits.now();
    let (opened_since, active_since) = limits.live_since(now);
    let row: Option<(Uuid, OffsetDateTime, OffsetDateTime)> =
        sqlx::query_as(store.live_statement())
            .bind(token_hash(token))
            .bind(now)
            .bind(opened_since)
            .bind(active_since)
            .bind(activity == Activity::Person)
            .fetch_optional(db)
            .await?;
    Ok(row.map(|(owner, opened_at, last_active_at)| {
        let last_active_at = match activity {
            Activity::Person => last_active_at.max(now),
            Activity::OwnRefresh => last_active_at,
        };
        LiveSession {
            owner,
            time_left: limits.remaining(opened_at, last_active_at, now),
        }
    }))
}

/// Deletes the sessions that have ended, agents' and requesters', with the ID tokens agents'
/// kept; rows another request holds go with a later call. A failure is only logged.
pub async fn forget_ended_sessions(db: &PgPool, limits: &SessionLimits) {
    let (opened_since, active_since) = limits.live_since(limits.now());
    for store in SessionStore::ALL {
        let deleted = sqlx::query(store.forget_statement())
            .bind(opened_since)
            .bind(active_since)
            .execute(db)
            .await;
        if let Err(error) = deleted {
            tracing::warn!(%error, ?store, "deleting ended sessions");
        }
    }
}

/// Deletes the sessions and the portal's sign-in links that have ended, again and again, `every`
/// so often.
pub async fn forget_ended_every(db: PgPool, limits: SessionLimits, every: std::time::Duration) {
    loop {
        forget_ended_sessions(&db, &limits).await;
        crate::portal::forget_ended_links(&db, limits.now()).await;
        tokio::time::sleep(every).await;
    }
}

pub fn hash_password(password: &str) -> anyhow::Result<String> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|error| anyhow!("hashing the password: {error}"))
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

pub(crate) fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Checks the credentials and opens a session at `now`. Returns the session token. An agent
/// without a local password is answered as a wrong password is.
pub async fn sign_in(
    db: &PgPool,
    email: &str,
    password: &str,
    now: OffsetDateTime,
) -> anyhow::Result<Option<String>> {
    let agent: Option<(Uuid, Option<String>)> = sqlx::query_as(
        "SELECT id, password_hash FROM agents WHERE email = $1 AND deactivated_at IS NULL",
    )
    .bind(email.trim().to_lowercase())
    .fetch_optional(db)
    .await?;
    let Some((agent_id, Some(hash))) = agent else {
        // Spend the same time as a wrong password, so that timing does not reveal addresses, or
        // which agents have no local password.
        let _ = verify_password(password, &DUMMY_HASH);
        return Ok(None);
    };
    if !verify_password(password, &hash) {
        return Ok(None);
    }
    let token = open_session(db, agent_id, OpenedWith::Password, None, now).await?;
    Ok(Some(token))
}

/// Ends the session a token opens in `store`, if there is one. Returns the ID token it kept when
/// it was still live, for signing out of the identity provider too: a session that had ended on
/// its own ends only the help desk's.
pub async fn end_session(
    db: &PgPool,
    store: SessionStore,
    token: &str,
    limits: &SessionLimits,
) -> sqlx::Result<Option<IdToken>> {
    let (opened_since, active_since) = limits.live_since(limits.now());
    let ended: Option<Option<String>> = sqlx::query_scalar(store.end_statement())
        .bind(token_hash(token))
        .bind(opened_since)
        .bind(active_since)
        .fetch_optional(db)
        .await?;
    Ok(ended.flatten().map(IdToken))
}

/// Ends the agent's session; see [`end_session`].
pub async fn sign_out(
    db: &PgPool,
    token: &str,
    limits: &SessionLimits,
) -> anyhow::Result<Option<IdToken>> {
    Ok(end_session(db, SessionStore::Agents, token, limits).await?)
}

/// The agent a session token belongs to, with what their role allows and their customer access
/// now, if the session is live and the agent not deactivated. A request of the agent's
/// (`Activity::Person`) starts the time without activity again.
pub async fn agent_for(
    db: &PgPool,
    token: &str,
    limits: &SessionLimits,
    activity: Activity,
) -> anyhow::Result<Option<SignedIn>> {
    let Some(session) = live_session(db, SessionStore::Agents, token, limits, activity).await?
    else {
        return Ok(None);
    };
    let row: Option<AgentRow> = sqlx::query_as(
        "SELECT a.id, a.email, a.name, a.password_hash IS NOT NULL, r.name, r.is_administrator,
                r.permissions, a.all_customers,
                array(SELECT ac.customer_id FROM agent_customers ac WHERE ac.agent_id = a.id)
         FROM agents a JOIN roles r ON r.id = a.role_id
         WHERE a.id = $1 AND a.deactivated_at IS NULL",
    )
    .bind(session.owner)
    .fetch_optional(db)
    .await?;
    Ok(row.map(
        |(
            id,
            email,
            name,
            has_local_password,
            role_name,
            administrator,
            permissions,
            all_customers,
            customers,
        )| SignedIn {
            id,
            email,
            name,
            has_local_password,
            role_name,
            grant: Grant::from_stored(administrator, &permissions),
            customer_access: CustomerAccess::from_stored(all_customers, customers),
            token: token.to_owned(),
            time_left: session.time_left,
        },
    ))
}

type AgentRow = (
    Uuid,
    String,
    String,
    bool,
    String,
    bool,
    Vec<String>,
    bool,
    Vec<Uuid>,
);

/// How long a session has left, as of the request.
#[derive(Debug, Clone, Copy)]
pub struct Remaining {
    /// Until it ends unless the agent does something.
    pub inactivity: Duration,
    /// Until its maximum from the sign-in, which nothing extends.
    pub maximum: Duration,
}

#[derive(Debug, Clone)]
pub struct SignedIn {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    /// Whether the agent has a local password.
    pub has_local_password: bool,
    pub role_name: String,
    /// What the agent's role allows, read with the session on every request.
    pub grant: Grant,
    /// The customers the agent may see and act on, read with the session on every request.
    pub customer_access: CustomerAccess,
    /// The session's token, so that changing one's password can keep this session.
    pub token: String,
    /// How long the session has left.
    pub time_left: Remaining,
}

/// A hash with the same cost as real ones, checked when the e-mail is unknown.
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash_password("no agent has this password").expect("hashing a constant"));

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_hashed_password_verifies_and_a_wrong_one_does_not() {
        let hash = hash_password("correct horse").unwrap();
        assert!(verify_password("correct horse", &hash));
        assert!(!verify_password("wrong horse", &hash));
    }

    #[test]
    fn the_dummy_hash_parses() {
        assert!(PasswordHash::new(&DUMMY_HASH).is_ok());
    }

    /// How a session was opened, as stored.
    pub async fn opened_with(db: &PgPool, token: &str) -> String {
        sqlx::query_scalar("SELECT opened_with FROM agent_sessions WHERE token_hash = $1")
            .bind(token_hash(token))
            .fetch_one(db)
            .await
            .unwrap()
    }

    /// The time every test clock starts at, which sessions opened outside the API open at, so
    /// that the API's limits find them just opened.
    pub fn now() -> OffsetDateTime {
        Clock::test().now()
    }

    /// Whether the session is live, by the limits by default, without counting as activity.
    pub async fn works(db: &PgPool, token: &str) -> bool {
        agent_for(db, token, &SessionLimits::for_tests(), Activity::OwnRefresh)
            .await
            .unwrap()
            .is_some()
    }

    /// An agent without a local password, as a first sign-in through an identity provider makes.
    pub async fn agent_without_local_password(db: &PgPool, email: &str) -> Uuid {
        let id = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO agents (id, email, name, password_hash, role_id)
             VALUES ($1, $2, 'Vera Lind', NULL, (SELECT id FROM roles WHERE is_default))",
        )
        .bind(id)
        .bind(email)
        .execute(db)
        .await
        .unwrap();
        id
    }

    #[sqlx::test]
    async fn an_agent_without_a_local_password_cannot_sign_in_with_one(db: PgPool) {
        agent_without_local_password(&db, "vera.lind@example.com").await;
        for password in ["", "any password at all"] {
            assert!(
                sign_in(&db, "vera.lind@example.com", password, now())
                    .await
                    .unwrap()
                    .is_none()
            );
        }
        let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM agent_sessions")
            .fetch_one(&db)
            .await
            .unwrap();
        assert_eq!(sessions, 0);
    }

    /// No local password is kept as no hash at all, never as an empty one.
    #[sqlx::test]
    async fn the_database_keeps_no_empty_password(db: PgPool) {
        let empty = sqlx::query(
            "INSERT INTO agents (id, email, name, password_hash, role_id)
             VALUES (gen_random_uuid(), 'bo@helpdesk.test', 'Bo', '',
                     (SELECT id FROM roles WHERE is_default))",
        )
        .execute(&db)
        .await;
        assert!(empty.is_err());
    }

    #[sqlx::test]
    async fn a_local_password_opens_a_session_opened_with_it(db: PgPool) {
        crate::agents::add(
            &db,
            &Grant::command_line(),
            "ada@helpdesk.test",
            "Ada",
            None,
            Some("ada's password"),
        )
        .await
        .unwrap();
        let token = sign_in(&db, "ada@helpdesk.test", "ada's password", now())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened_with(&db, &token).await, "password");
    }

    /// A sign-in whose password is checked as local sign-in goes off opens no session, and says
    /// why rather than failing.
    #[sqlx::test]
    async fn a_local_password_opens_no_session_once_local_sign_in_is_off(db: PgPool) {
        crate::agents::add(
            &db,
            &Grant::command_line(),
            "ada@helpdesk.test",
            "Ada",
            None,
            Some("ada's password"),
        )
        .await
        .unwrap();
        // As the switch does, between the core's look at the setting and the session.
        sqlx::query("UPDATE installation_settings SET local_sign_in = false")
            .execute(&db)
            .await
            .unwrap();
        let refused = sign_in(&db, "ada@helpdesk.test", "ada's password", now()).await;
        assert!(
            matches!(&refused, Err(e) if e.is::<crate::local_sign_in::Off>()),
            "{refused:?}"
        );
    }
}
