//! Managing agents: adding them, their roles, customer access, passwords, how they sign in and
//! deactivation (ADR 0007, ADR 0012).

use serde::Serialize;
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth;
use crate::clock::Clock;
use crate::customer_access::{
    CustomerAccess, CustomerAccessChange, CustomerAccessView, DefaultCustomerAccess,
};
use crate::error::{Error, Result, rule};
use crate::roles::{self, Grant, Permission};
use crate::ticket_history::{NewAssignee, UnassignedBecause};

/// The shortest password an agent may choose; generated ones are longer.
pub const MIN_PASSWORD_CHARS: usize = 12;

/// An agent as those who manage agents see them.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct AgentAccount {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub role_id: Uuid,
    pub role_name: String,
    /// Whether the agent's role is the Administrator role.
    pub administrator: bool,
    /// When the agent was deactivated; empty while they work at the help desk.
    #[serde(with = "time::serde::rfc3339::option")]
    pub deactivated_at: Option<OffsetDateTime>,
    /// Whether the agent has a local password.
    pub has_local_password: bool,
    /// Whether the agent has an identity of an identity provider linked to them.
    pub has_linked_identity: bool,
    /// When the agent last signed in, with a local password or through the identity provider;
    /// empty if they never did.
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_signed_in_at: Option<OffsetDateTime>,
    /// The customers the agent may see and act on.
    #[sqlx(json)]
    pub customer_access: CustomerAccessView,
}

/// Every agent: active ones first, then by name.
pub async fn list(db: &PgPool) -> Result<Vec<AgentAccount>> {
    Ok(sqlx::query_as(
        "SELECT a.id, a.email, a.name, a.role_id, r.name AS role_name,
                r.is_administrator AS administrator, a.deactivated_at,
                a.password_hash IS NOT NULL AS has_local_password,
                EXISTS (SELECT 1 FROM agent_identities i WHERE i.agent_id = a.id)
                    AS has_linked_identity,
                a.last_signed_in_at,
                CASE WHEN a.all_customers THEN jsonb_build_object('kind', 'all')
                ELSE jsonb_build_object('kind', 'list', 'customers', coalesce(
                    (SELECT jsonb_agg(jsonb_build_object('id', c.id, 'name', c.name,
                                                         'is_help_desk', c.is_help_desk)
                                      ORDER BY lower(c.name), c.id)
                     FROM agent_customers ac JOIN customers c ON c.id = ac.customer_id
                     WHERE ac.agent_id = a.id),
                    '[]'::jsonb))
                END AS customer_access
         FROM agents a JOIN roles r ON r.id = a.role_id
         ORDER BY a.deactivated_at IS NOT NULL, lower(a.name)",
    )
    .fetch_all(db)
    .await?)
}

/// An e-mail address as agents' addresses are kept: trimmed and in lower case.
pub fn normalized_email(email: &str) -> String {
    email.trim().to_lowercase()
}

/// Whether an agent other than `except` has the (normalized) address `email`.
pub async fn email_taken(
    db: impl sqlx::PgExecutor<'_>,
    email: &str,
    except: Option<Uuid>,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agents WHERE email = $1 AND id IS DISTINCT FROM $2)",
    )
    .bind(email)
    .bind(except)
    .fetch_one(db)
    .await
}

pub async fn id_by_email(db: &PgPool, email: &str) -> Result<Uuid> {
    sqlx::query_scalar("SELECT id FROM agents WHERE email = $1")
        .bind(normalized_email(email))
        .fetch_optional(db)
        .await?
        .ok_or(Error::NotFound("agent"))
}

fn check_password(password: &str) -> Result<()> {
    if password.chars().count() < MIN_PASSWORD_CHARS {
        return rule(format!(
            "a password needs at least {MIN_PASSWORD_CHARS} characters"
        ));
    }
    Ok(())
}

/// A password for an agent to use until they choose their own.
pub fn generate_password() -> String {
    // Two v4 UUIDs: 244 random bits from the operating system's generator.
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// A new agent; the password, when the caller gave none, is generated and returned once.
pub struct Added {
    pub id: Uuid,
    pub generated_password: Option<String>,
}

/// Adds an agent with `role`, or else the Administrator role for the very first agent and the
/// default role for later ones. `by` must hold every permission the role has.
pub async fn add(
    db: &PgPool,
    by: &Grant,
    email: &str,
    name: &str,
    role: Option<Uuid>,
    password: Option<&str>,
) -> Result<Added> {
    by.require(Permission::ManageAgents)?;
    let (email, name) = email_and_name(email, name)?;
    if let Some(password) = password {
        check_password(password)?;
    }
    let mut tx = db.begin().await?;
    let role = match role {
        Some(role) => role,
        None => {
            let first: bool = sqlx::query_scalar("SELECT NOT EXISTS (SELECT 1 FROM agents)")
                .fetch_one(&mut *tx)
                .await?;
            if first {
                roles::administrator_id(&mut tx).await?
            } else {
                default_role(&mut tx).await?
            }
        }
    };
    let (grant, _) = roles::grant_of(&mut tx, role).await?;
    by.require_covers(&grant, "give a role")?;
    let generated = password.is_none().then(generate_password);
    let password = password.or(generated.as_deref()).unwrap_or_default();
    let id = insert(
        &mut tx,
        &email,
        name,
        role,
        Some(&auth::hash_password(password)?),
    )
    .await?;
    tx.commit().await?;
    Ok(Added {
        id,
        generated_password: generated,
    })
}

/// The role new agents get when none is named.
pub(crate) async fn default_role(tx: &mut Transaction<'_, Postgres>) -> Result<Uuid> {
    let id: Option<Uuid> = sqlx::query_scalar("SELECT id FROM roles WHERE is_default")
        .fetch_optional(&mut **tx)
        .await?;
    id.ok_or_else(|| Error::Rule("there is no default role for new agents: name one".into()))
}

/// The customer access new agents get, beside the default role.
pub async fn default_customer_access(db: &PgPool) -> Result<DefaultCustomerAccess> {
    let all: bool =
        sqlx::query_scalar("SELECT new_agents_have_all_customers FROM installation_settings")
            .fetch_one(db)
            .await?;
    Ok(if all {
        DefaultCustomerAccess::All
    } else {
        DefaultCustomerAccess::NoCustomer
    })
}

/// Sets the customer access new agents get; the agents there already keep theirs. The caller
/// checks that `by` has access to all customers.
pub async fn set_default_customer_access(
    db: &PgPool,
    by: &Grant,
    access: DefaultCustomerAccess,
) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    sqlx::query("UPDATE installation_settings SET new_agents_have_all_customers = $1")
        .bind(access == DefaultCustomerAccess::All)
        .execute(db)
        .await?;
    Ok(())
}

/// Inserts an agent with `role`, and with the hash of their local password or none: every new
/// agent goes through here, whoever makes them. The address and the name are kept as every
/// agent's are, and no other agent may have the address. The agent gets the installation's default
/// customer access, or access to all customers with the Administrator role.
pub(crate) async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    email: &str,
    name: &str,
    role: Uuid,
    password_hash: Option<&str>,
) -> Result<Uuid> {
    let (email, name) = email_and_name(email, name)?;
    if email_taken(&mut **tx, &email, None).await? {
        return rule(format!(
            "there is already an agent with the address {email}"
        ));
    }
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO agents (id, email, name, password_hash, role_id, all_customers)
         SELECT $1, $2, $3, $4, $5, s.new_agents_have_all_customers
             OR EXISTS (SELECT 1 FROM roles WHERE id = $5 AND is_administrator)
         FROM installation_settings s",
    )
    .bind(id)
    .bind(&email)
    .bind(name)
    .bind(password_hash)
    .bind(role)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Whether a (normalized) address can be an agent's: something on both sides of an `@`.
pub fn is_address(email: &str) -> bool {
    email.contains('@') && !email.starts_with('@') && !email.ends_with('@')
}

/// The e-mail address, in lower case, and the name, trimmed, of an agent.
fn email_and_name<'a>(email: &str, name: &'a str) -> Result<(String, &'a str)> {
    let email = normalized_email(email);
    if !is_address(&email) {
        return rule("an agent needs an e-mail address");
    }
    let name = name.trim();
    if name.is_empty() {
        return rule("an agent needs a name");
    }
    Ok((email, name))
}

/// Changes an agent's e-mail address and name. Those of an agent linked to an identity
/// provider come from it and are not edited here.
pub async fn edit(db: &PgPool, by: &Grant, agent: Uuid, email: &str, name: &str) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    let (email, name) = email_and_name(email, name)?;
    let mut tx = db.begin().await?;
    lock_for_change(
        &mut tx,
        by,
        agent,
        "change the name and e-mail of this agent",
    )
    .await?;
    let linked: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM agent_identities WHERE agent_id = $1)")
            .bind(agent)
            .fetch_one(&mut *tx)
            .await?;
    if linked {
        return rule(
            "this agent signs in through the identity provider, which their name and e-mail \
             come from",
        );
    }
    if email_taken(&mut *tx, &email, Some(agent)).await? {
        return rule(format!(
            "there is already an agent with the address {email}"
        ));
    }
    sqlx::query("UPDATE agents SET email = $2, name = $3 WHERE id = $1")
        .bind(agent)
        .bind(&email)
        .bind(name)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Locks the Administrator role, so that two changes cannot each think the other leaves an
/// Administrator in place, and checks that `by` holds everything the agent's role allows, which it
/// returns.
async fn lock_for_change(
    tx: &mut Transaction<'_, Postgres>,
    by: &Grant,
    agent: Uuid,
    what: &str,
) -> Result<Grant> {
    roles::lock_administrator_role(tx).await?;
    let role: Option<Uuid> =
        sqlx::query_scalar("SELECT role_id FROM agents WHERE id = $1 FOR UPDATE")
            .bind(agent)
            .fetch_optional(&mut **tx)
            .await?;
    let role = role.ok_or(Error::NotFound("agent"))?;
    let (grant, _) = roles::grant_of(tx, role).await?;
    by.require_covers(&grant, what)?;
    Ok(grant)
}

/// Refuses a change that leaves no active agent with the Administrator role.
async fn an_administrator_remains(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM agents a JOIN roles r ON r.id = a.role_id
         WHERE r.is_administrator AND a.deactivated_at IS NULL",
    )
    .fetch_one(&mut **tx)
    .await?;
    if remaining == 0 {
        return rule("at least one active agent must keep the Administrator role");
    }
    Ok(())
}

/// Gives the agent another role. The Administrator role comes with access to all customers.
pub async fn set_role(db: &PgPool, by: &Grant, agent: Uuid, role: Uuid) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    let mut tx = db.begin().await?;
    lock_for_change(&mut tx, by, agent, "change the role of this agent").await?;
    let (grant, _) = roles::grant_of(&mut tx, role).await?;
    by.require_covers(&grant, "give this role")?;
    sqlx::query(
        "UPDATE agents SET role_id = $2, all_customers = all_customers OR $3 WHERE id = $1",
    )
    .bind(agent)
    .bind(role)
    .bind(grant.administrator)
    .execute(&mut *tx)
    .await?;
    an_administrator_remains(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Gives another agent access to all customers or to a list of them, which applies from their next
/// request. The Administrator always has access to all customers, so a list is refused for them.
/// The tickets assigned to the agent that are not closed lose their assignee unless their customer
/// is on the list, as when the agent is deactivated, which their history says; returns how many did.
/// The agent `actor`, who makes the change, needs access to all customers.
pub async fn set_customer_access(
    db: &PgPool,
    clock: &Clock,
    by: &Grant,
    actor: Uuid,
    agent: Uuid,
    access: &CustomerAccessChange,
) -> Result<u64> {
    by.require(Permission::ManageAgents)?;
    if actor == agent {
        return rule(
            "you cannot change your own customer access: another agent who manages agents can",
        );
    }
    let mut tx = db.begin().await?;
    if let CustomerAccessChange::List { customer_ids } = access {
        // The list refers to its customers: they are taken before the agent, as by every change to
        // a customer that then records the agent who makes it.
        crate::customers::lock_to_refer_to(&mut tx, customer_ids).await?;
    }
    lock_acting_on(&mut tx, actor, agent).await?;
    let role = lock_for_change(
        &mut tx,
        by,
        agent,
        "change the customer access of this agent",
    )
    .await?;
    let unassigned = match access {
        CustomerAccessChange::All => {
            // The database clears the list (migration 0040).
            sqlx::query("UPDATE agents SET all_customers = true WHERE id = $1")
                .bind(agent)
                .execute(&mut *tx)
                .await?;
            0
        }
        CustomerAccessChange::List { customer_ids } => {
            if role.administrator {
                return rule(
                    "an Administrator always has access to all customers: give them another role \
                     first",
                );
            }
            let mut wanted = customer_ids.clone();
            wanted.sort_unstable();
            wanted.dedup();
            // Offboarded customers count: an agent may keep access to their history.
            let known: i64 =
                sqlx::query_scalar("SELECT count(*) FROM customers WHERE id = ANY($1)")
                    .bind(&wanted)
                    .fetch_one(&mut *tx)
                    .await?;
            if usize::try_from(known).ok() != Some(wanted.len()) {
                return Err(Error::NotFound("customer"));
            }
            sqlx::query("UPDATE agents SET all_customers = false WHERE id = $1")
                .bind(agent)
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM agent_customers WHERE agent_id = $1")
                .bind(agent)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO agent_customers (agent_id, customer_id) SELECT $1, unnest($2::uuid[])",
            )
            .bind(agent)
            .bind(&wanted)
            .execute(&mut *tx)
            .await?;
            let because = UnassignedBecause::CustomerAccessChanged;
            unassign(&mut tx, clock, agent, &wanted, because, Some(actor)).await?
        }
    };
    tx.commit().await?;
    Ok(unassigned)
}

/// Takes the agent off the tickets assigned to them that are not closed, but those of the
/// customers in `keep`: every one of them when `keep` is empty. Their history says why and who, if an
/// agent, made the change that did it, locked by the caller as `agent` is. Returns how many.
async fn unassign(
    tx: &mut Transaction<'_, Postgres>,
    clock: &Clock,
    agent: Uuid,
    keep: &[Uuid],
    because: UnassignedBecause,
    actor: Option<Uuid>,
) -> Result<u64> {
    // By number, as linking an asset into another by hand takes the ones it changes.
    let tickets: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM tickets
         WHERE assignee_id = $1 AND state <> 'closed' AND NOT customer_id = ANY($2)
         ORDER BY number
         FOR NO KEY UPDATE",
    )
    .bind(agent)
    .bind(keep)
    .fetch_all(&mut **tx)
    .await?;
    let to = NewAssignee::Lost(because);
    crate::ticket_history::record_assignee(tx, &tickets, to, actor, clock.now()).await?;
    Ok(
        sqlx::query("UPDATE tickets SET assignee_id = NULL, updated_at = now() WHERE id = ANY($1)")
            .bind(&tickets)
            .execute(&mut **tx)
            .await?
            .rows_affected(),
    )
}

/// Locks `actor`, who makes a change to `agent` that the history of tickets records them for, and
/// `agent`, in the one order of agents, after the Administrator role as [`lock_for_change`] does, which
/// then finds them locked. The actor's session has ended when they were deactivated meanwhile, and they
/// may no longer manage agents without access to all customers.
async fn lock_acting_on(
    tx: &mut Transaction<'_, Postgres>,
    actor: Uuid,
    agent: Uuid,
) -> Result<()> {
    roles::lock_administrator_role(tx).await?;
    // Only the one who changes is held against what merely refers to them.
    for id in [actor.min(agent), actor.max(agent)] {
        if id == agent {
            sqlx::query("SELECT 1 FROM agents WHERE id = $1 FOR UPDATE")
                .bind(id)
                .execute(&mut **tx)
                .await?;
        } else {
            crate::tickets::lock_agents(tx, &[id]).await?;
        }
    }
    lock_signed_in(tx, actor)
        .await?
        .require_all("manage agents")
}

/// Locks the agent making a change to the customer, before its tickets, and checks that they still
/// may: their session has ended when they were deactivated meanwhile, and `what` is not found when
/// the customer is no longer within their access.
pub(crate) async fn lock_acting(
    tx: &mut Transaction<'_, Postgres>,
    agent: Uuid,
    customer: Uuid,
    what: &'static str,
) -> Result<()> {
    lock_signed_in(tx, agent)
        .await?
        .require_customer(customer, what)
}

/// Locks the agent making a change that records them, before the tickets it changes, as
/// deactivating them and changing their customer access do, and gives their access as it is now:
/// their session has ended when they were deactivated meanwhile.
pub(crate) async fn lock_signed_in(
    tx: &mut Transaction<'_, Postgres>,
    agent: Uuid,
) -> Result<CustomerAccess> {
    crate::tickets::lock_agents(tx, &[agent]).await?;
    let (active, all, list): (bool, bool, Vec<Uuid>) = sqlx::query_as(
        "SELECT deactivated_at IS NULL, all_customers,
                ARRAY(SELECT customer_id FROM agent_customers WHERE agent_id = agents.id)
         FROM agents WHERE id = $1",
    )
    .bind(agent)
    .fetch_one(&mut **tx)
    .await?;
    if !active {
        return Err(Error::SessionEnded);
    }
    Ok(CustomerAccess::from_stored(all, list))
}

/// Sets another agent's password, the given one or a generated one (returned), and ends all of
/// that agent's sessions.
pub async fn reset_password(
    db: &PgPool,
    by: &Grant,
    agent: Uuid,
    password: Option<&str>,
) -> Result<Option<String>> {
    by.require(Permission::ManageAgents)?;
    if let Some(password) = password {
        check_password(password)?;
    }
    let mut tx = db.begin().await?;
    lock_for_change(&mut tx, by, agent, "reset the password of this agent").await?;
    let generated = password.is_none().then(generate_password);
    let password = password.or(generated.as_deref()).unwrap_or_default();
    sqlx::query("UPDATE agents SET password_hash = $2 WHERE id = $1")
        .bind(agent)
        .bind(auth::hash_password(password)?)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM agent_sessions WHERE agent_id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(generated)
}

/// The refusal of changing one's own password by an agent who has no local password.
pub fn no_local_password() -> Error {
    Error::Rule(
        "you have no local password: you sign in through the identity provider, and an \
         administrator can give you a password"
            .into(),
    )
}

/// An agent changes their own password; every session but `keep_session`, the one they ask from,
/// ends. `None`, and nothing changes, when `current` is not their password. An agent without a
/// local password has none to change. Refused when `keep_session` has ended, as it does when
/// another agent resets the password or deactivates the agent: judged with the agent locked, so
/// that the change never undoes theirs.
pub async fn change_own_password(
    db: &PgPool,
    agent: Uuid,
    keep_session: &str,
    current: &str,
    new: &str,
) -> Result<Option<()>> {
    let mut tx = db.begin().await?;
    let hash: Option<String> =
        sqlx::query_scalar("SELECT password_hash FROM agents WHERE id = $1 FOR UPDATE")
            .bind(agent)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Error::NotFound("agent"))?;
    // A statement of its own, which sees what whoever had the agent locked has done.
    let signed_in: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agent_sessions WHERE agent_id = $1 AND token_hash = $2)",
    )
    .bind(agent)
    .bind(auth::token_hash(keep_session))
    .fetch_one(&mut *tx)
    .await?;
    if !signed_in {
        return Err(Error::SessionEnded);
    }
    let hash = hash.ok_or_else(no_local_password)?;
    if !auth::verify_password(current, &hash) {
        return Ok(None);
    }
    check_password(new)?;
    sqlx::query("UPDATE agents SET password_hash = $2 WHERE id = $1")
        .bind(agent)
        .bind(auth::hash_password(new)?)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM agent_sessions WHERE agent_id = $1 AND token_hash <> $2")
        .bind(agent)
        .bind(auth::token_hash(keep_session))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Some(()))
}

/// Deactivates an agent, who leaves the help desk: their sessions end and the tickets assigned to
/// them that are not closed lose their assignee, which their history says. Returns how many tickets
/// did. `actor` is the agent who makes the change, who needs access to all customers; `None` from the
/// command line.
pub async fn deactivate(
    db: &PgPool,
    clock: &Clock,
    by: &Grant,
    actor: Option<Uuid>,
    agent: Uuid,
) -> Result<u64> {
    by.require(Permission::ManageAgents)?;
    let mut tx = db.begin().await?;
    if let Some(actor) = actor {
        lock_acting_on(&mut tx, actor, agent).await?;
    }
    lock_for_change(&mut tx, by, agent, "deactivate this agent").await?;
    sqlx::query("UPDATE agents SET deactivated_at = coalesce(deactivated_at, now()) WHERE id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM agent_sessions WHERE agent_id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    let because = UnassignedBecause::AgentDeactivated;
    let unassigned = unassign(&mut tx, clock, agent, &[], because, actor).await?;
    an_administrator_remains(&mut tx).await?;
    tx.commit().await?;
    Ok(unassigned)
}

/// Refuses a change of how an agent signs in made by that agent: another agent who manages
/// agents makes it, so that nobody takes away the way they are signed in with by mistake.
fn not_oneself(actor: Uuid, agent: Uuid) -> Result<()> {
    if actor == agent {
        return rule(
            "you cannot change how you sign in yourself: another agent who manages agents can",
        );
    }
    Ok(())
}

/// How the agent can sign in, read under the lock of [`lock_for_change`]: whether they have a
/// local password, and the issuers of the identity providers whose identities are linked to them.
async fn ways_to_sign_in(
    tx: &mut Transaction<'_, Postgres>,
    agent: Uuid,
) -> Result<(bool, Vec<String>)> {
    let has_local_password: bool =
        sqlx::query_scalar("SELECT password_hash IS NOT NULL FROM agents WHERE id = $1")
            .bind(agent)
            .fetch_one(&mut **tx)
            .await?;
    let issuers: Vec<String> =
        sqlx::query_scalar("SELECT issuer FROM agent_identities WHERE agent_id = $1")
            .bind(agent)
            .fetch_all(&mut **tx)
            .await?;
    Ok((has_local_password, issuers))
}

/// Unlinks the agent's identities, which ends the sessions they opened through the identity
/// provider. Refused unless the agent has a local password: linking again at their next sign-in
/// needs the provider to vouch for their e-mail and the authorized group to let them in, so
/// without a password they could be left with no way to sign in.
pub async fn unlink_identity(db: &PgPool, by: &Grant, actor: Uuid, agent: Uuid) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    not_oneself(actor, agent)?;
    let mut tx = db.begin().await?;
    lock_for_change(&mut tx, by, agent, "unlink the identity of this agent").await?;
    let (has_local_password, issuers) = ways_to_sign_in(&mut tx, agent).await?;
    if issuers.is_empty() {
        return rule("this agent has no identity of an identity provider linked to them");
    }
    if !has_local_password {
        return rule(
            "this agent has no local password: unlinked, they might not be able to sign in at \
             all: reset their password first",
        );
    }
    // The database ends the sessions opened through the identity provider (migration 0030).
    sqlx::query("DELETE FROM agent_identities WHERE agent_id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Removes the agent's local password, which ends the sessions they opened with it. `provider`
/// is the issuer of the identity provider configured now, if any. Refused unless an identity of
/// that provider is linked to the agent: without it they could not sign in at all.
pub async fn remove_local_password(
    db: &PgPool,
    by: &Grant,
    actor: Uuid,
    agent: Uuid,
    provider: Option<&str>,
) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    not_oneself(actor, agent)?;
    let mut tx = db.begin().await?;
    lock_for_change(
        &mut tx,
        by,
        agent,
        "remove the local password of this agent",
    )
    .await?;
    let (has_local_password, issuers) = ways_to_sign_in(&mut tx, agent).await?;
    if !has_local_password {
        return rule("this agent has no local password");
    }
    if !provider.is_some_and(|provider| issuers.iter().any(|issuer| issuer == provider)) {
        return rule(
            "this agent has not signed in through the identity provider configured now: without \
             their local password they could not sign in at all",
        );
    }
    // The database ends the sessions opened with the password (migration 0030).
    sqlx::query("UPDATE agents SET password_hash = NULL WHERE id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// Lets a deactivated agent sign in and be assigned again.
pub async fn reactivate(db: &PgPool, by: &Grant, agent: Uuid) -> Result<()> {
    by.require(Permission::ManageAgents)?;
    let mut tx = db.begin().await?;
    lock_for_change(&mut tx, by, agent, "reactivate this agent").await?;
    sqlx::query("UPDATE agents SET deactivated_at = NULL WHERE id = $1")
        .bind(agent)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn grant(permissions: &[Permission]) -> Grant {
        Grant {
            administrator: false,
            permissions: permissions.to_vec(),
        }
    }

    async fn role_named(db: &PgPool, name: &str) -> Uuid {
        roles::id_by_name(db, name).await.unwrap()
    }

    #[sqlx::test]
    async fn the_first_agent_is_an_administrator_and_later_ones_get_the_default(db: PgPool) {
        let cli = Grant::command_line();
        let first = add(&db, &cli, "Ada@Helpdesk.test", "Ada", None, None)
            .await
            .unwrap();
        assert_eq!(first.generated_password.as_ref().map(String::len), Some(64));
        let second = add(
            &db,
            &cli,
            "bo@helpdesk.test",
            "Bo",
            None,
            Some("twelve chars"),
        )
        .await
        .unwrap();
        assert!(second.generated_password.is_none());
        let agents = list(&db).await.unwrap();
        let ada = agents.iter().find(|a| a.id == first.id).unwrap();
        assert_eq!(ada.email, "ada@helpdesk.test");
        assert!(ada.administrator);
        let bo = agents.iter().find(|a| a.id == second.id).unwrap();
        assert_eq!(bo.role_name, "Agent");
        assert!(matches!(
            add(&db, &cli, "bo@helpdesk.test", "Bo", None, None).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            add(&db, &cli, "cy@helpdesk.test", "Cy", None, Some("short")).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn the_last_administrator_stays(db: PgPool) {
        let cli = Grant::command_line();
        let ada = add(&db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap()
            .id;
        let agent = role_named(&db, "Agent").await;
        assert!(matches!(
            set_role(&db, &cli, ada, agent).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            deactivate(&db, &Clock::system(), &cli, None, ada).await,
            Err(Error::Rule(_))
        ));

        let admin = role_named(&db, "Administrator").await;
        let bo = add(&db, &cli, "bo@helpdesk.test", "Bo", Some(admin), None)
            .await
            .unwrap()
            .id;
        deactivate(&db, &Clock::system(), &cli, None, bo)
            .await
            .unwrap();
        // A deactivated Administrator does not count.
        assert!(matches!(
            set_role(&db, &cli, ada, agent).await,
            Err(Error::Rule(_))
        ));
        reactivate(&db, &cli, bo).await.unwrap();
        set_role(&db, &cli, ada, agent).await.unwrap();
    }

    #[sqlx::test]
    async fn nobody_hands_out_more_than_they_hold(db: PgPool) {
        let cli = Grant::command_line();
        add(&db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap();
        let admin = role_named(&db, "Administrator").await;
        let agent = role_named(&db, "Agent").await;
        let manager = grant(&[Permission::ManageAgents, Permission::WorkTickets]);
        let workers = roles::create(&db, &cli, "Workers", &[Permission::WorkTickets])
            .await
            .unwrap();

        // The default role also allows replying, which the manager does not hold.
        assert!(matches!(
            add(&db, &manager, "bo@helpdesk.test", "Bo", None, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            add(&db, &manager, "bo@helpdesk.test", "Bo", Some(admin), None).await,
            Err(Error::Forbidden(_))
        ));
        let bo = add(&db, &manager, "bo@helpdesk.test", "Bo", Some(workers), None)
            .await
            .unwrap()
            .id;
        assert!(matches!(
            set_role(&db, &manager, bo, agent).await,
            Err(Error::Forbidden(_))
        ));
        let ada = id_by_email(&db, "ada@helpdesk.test").await.unwrap();
        assert!(matches!(
            reset_password(&db, &manager, ada, None).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            deactivate(&db, &Clock::system(), &manager, None, ada).await,
            Err(Error::Forbidden(_))
        ));
        reset_password(&db, &manager, bo, None).await.unwrap();
        assert!(matches!(
            deactivate(
                &db,
                &Clock::system(),
                &grant(&[Permission::WorkTickets]),
                None,
                bo
            )
            .await,
            Err(Error::Forbidden(_))
        ));
    }

    #[sqlx::test]
    async fn deactivating_ends_sessions_and_unassigns_open_tickets(db: PgPool) {
        let cli = Grant::command_line();
        add(&db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap();
        let bo = add(
            &db,
            &cli,
            "bo@helpdesk.test",
            "Bo",
            None,
            Some("bo's password"),
        )
        .await
        .unwrap()
        .id;
        let token = auth::sign_in(&db, "bo@helpdesk.test", "bo's password", auth::tests::now())
            .await
            .unwrap()
            .unwrap();
        let customer = testing::customer(&db, "Brightfield").await;
        let open = testing::ticket(&db, customer, None, "<a@brightfield.test>").await;
        let closed = testing::ticket(&db, customer, None, "<b@brightfield.test>").await;
        for number in [open, closed] {
            testing::assign(&db, number, Some(bo)).await.unwrap();
        }
        testing::set_state(&db, closed, crate::tickets::TicketState::Closed)
            .await
            .unwrap();

        assert_eq!(
            deactivate(&db, &Clock::system(), &cli, None, bo)
                .await
                .unwrap(),
            1
        );
        assert!(!auth::tests::works(&db, &token).await);
        assert!(
            auth::sign_in(&db, "bo@helpdesk.test", "bo's password", auth::tests::now())
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            testing::assign(&db, open, Some(bo)).await,
            Err(Error::Rule(_))
        ));
        let assignee = |number: i64| {
            sqlx::query_scalar::<_, Option<Uuid>>(
                "SELECT assignee_id FROM tickets WHERE number = $1",
            )
            .bind(number)
            .fetch_one(&db)
        };
        assert_eq!(assignee(open).await.unwrap(), None);
        assert_eq!(assignee(closed).await.unwrap(), Some(bo));

        reactivate(&db, &cli, bo).await.unwrap();
        assert!(
            auth::sign_in(&db, "bo@helpdesk.test", "bo's password", auth::tests::now())
                .await
                .unwrap()
                .is_some()
        );
    }

    #[sqlx::test]
    async fn changing_ones_own_password_needs_the_current_one(db: PgPool) {
        let cli = Grant::command_line();
        let ada = add(
            &db,
            &cli,
            "ada@helpdesk.test",
            "Ada",
            None,
            Some("first password"),
        )
        .await
        .unwrap()
        .id;
        let here = auth::sign_in(
            &db,
            "ada@helpdesk.test",
            "first password",
            auth::tests::now(),
        )
        .await
        .unwrap()
        .unwrap();
        let elsewhere = auth::sign_in(
            &db,
            "ada@helpdesk.test",
            "first password",
            auth::tests::now(),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            change_own_password(&db, ada, &here, "wrong password", "second password")
                .await
                .unwrap()
                .is_none()
        );
        assert!(matches!(
            change_own_password(&db, ada, &here, "first password", "short").await,
            Err(Error::Rule(_))
        ));
        assert!(
            change_own_password(&db, ada, &here, "first password", "second password")
                .await
                .unwrap()
                .is_some()
        );
        assert!(auth::tests::works(&db, &here).await);
        assert!(!auth::tests::works(&db, &elsewhere).await);
        assert!(
            auth::sign_in(
                &db,
                "ada@helpdesk.test",
                "second password",
                auth::tests::now()
            )
            .await
            .unwrap()
            .is_some()
        );
    }

    /// An agent without a local password has none to change; whoever manages agents, or the
    /// command line, can give them one.
    #[sqlx::test]
    async fn an_agent_without_a_local_password_is_given_one_by_who_manages_agents(db: PgPool) {
        let cli = Grant::command_line();
        add(&db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap();
        let vera = auth::tests::agent_without_local_password(&db, "vera.lind@example.com").await;
        let session = auth::open_session(
            &db,
            vera,
            auth::OpenedWith::OpenIdConnect,
            None,
            auth::tests::now(),
        )
        .await
        .unwrap();
        assert!(matches!(
            change_own_password(&db, vera, &session, "", "a new password").await,
            Err(Error::Rule(_))
        ));
        assert!(
            auth::sign_in(
                &db,
                "vera.lind@example.com",
                "a new password",
                auth::tests::now()
            )
            .await
            .unwrap()
            .is_none()
        );
        assert!(list(&db).await.unwrap().iter().any(|a| a.id == vera));

        reset_password(&db, &cli, vera, Some("vera's own password"))
            .await
            .unwrap();
        assert!(
            auth::sign_in(
                &db,
                "vera.lind@example.com",
                "vera's own password",
                auth::tests::now()
            )
            .await
            .unwrap()
            .is_some()
        );
    }

    fn identity_of(subject: &str, email: &str) -> crate::identities::Identity {
        crate::identities::Identity {
            issuer: ISSUER.to_owned(),
            subject: subject.to_owned(),
            email: Some(email.to_owned()),
            email_verified: true,
            name: None,
            authorized_group: crate::identities::AuthorizedGroup::NotConfigured,
            id_token: None,
        }
    }

    const ISSUER: &str = "https://login.example.com/realms/staff";

    /// Signs the agent with `email` in through the identity provider, linking them the first
    /// time; the session's token.
    async fn through_provider(db: &PgPool, subject: &str, email: &str) -> String {
        crate::identities::sign_in(db, &identity_of(subject, email), auth::tests::now())
            .await
            .unwrap()
            .unwrap()
            .token
    }

    fn listed(agents: &[AgentAccount], id: Uuid) -> &AgentAccount {
        agents.iter().find(|a| a.id == id).unwrap()
    }

    #[sqlx::test]
    async fn the_list_shows_how_each_agent_signs_in_and_when_they_last_did(db: PgPool) {
        let cli = Grant::command_line();
        let ada = add(
            &db,
            &cli,
            "ada@helpdesk.test",
            "Ada",
            None,
            Some("ada's password"),
        )
        .await
        .unwrap()
        .id;
        let lena = add(&db, &cli, "lena.marsh@example.com", "Lena", None, None)
            .await
            .unwrap()
            .id;
        let vera = auth::tests::agent_without_local_password(&db, "vera.lind@example.com").await;

        let agents = list(&db).await.unwrap();
        let ada_listed = listed(&agents, ada);
        assert!(ada_listed.has_local_password && !ada_listed.has_linked_identity);
        assert_eq!(ada_listed.last_signed_in_at, None);
        let vera_listed = listed(&agents, vera);
        assert!(!vera_listed.has_local_password && !vera_listed.has_linked_identity);

        let token = auth::sign_in(
            &db,
            "ada@helpdesk.test",
            "ada's password",
            auth::tests::now(),
        )
        .await
        .unwrap()
        .unwrap();
        through_provider(&db, "sub-lena", "lena.marsh@example.com").await;
        // Signing out ends the session, not the record of the sign-in.
        auth::sign_out(&db, &token, &auth::SessionLimits::for_tests())
            .await
            .unwrap();

        let agents = list(&db).await.unwrap();
        assert!(listed(&agents, ada).last_signed_in_at.is_some());
        let lena_listed = listed(&agents, lena);
        assert!(lena_listed.has_local_password && lena_listed.has_linked_identity);
        assert!(lena_listed.last_signed_in_at.is_some());
        assert_eq!(listed(&agents, vera).last_signed_in_at, None);
    }

    /// Every session opened counts as a sign-in, however it is opened: the database keeps the
    /// time, so that no way of opening one forgets it.
    #[sqlx::test]
    async fn the_database_records_every_sign_in(db: PgPool) {
        let vera = auth::tests::agent_without_local_password(&db, "vera.lind@example.com").await;
        sqlx::query(
            "INSERT INTO agent_sessions (token_hash, agent_id, opened_with, last_active_at)
             VALUES ('\\x01', $1, 'openid_connect', now())",
        )
        .bind(vera)
        .execute(&db)
        .await
        .unwrap();
        let (last, opened): (Option<OffsetDateTime>, OffsetDateTime) = sqlx::query_as(
            "SELECT a.last_signed_in_at, s.created_at
             FROM agents a JOIN agent_sessions s ON s.agent_id = a.id WHERE a.id = $1",
        )
        .bind(vera)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(last, Some(opened));
    }

    /// Ada, the first agent and an Administrator, who acts; and Lena, with a local password and
    /// an identity of the provider, signed in both ways: her two sessions' tokens.
    async fn lena_signed_in_both_ways(db: &PgPool) -> (Uuid, Uuid, String, String) {
        let cli = Grant::command_line();
        let ada = add(db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap()
            .id;
        let lena = add(
            db,
            &cli,
            "lena.marsh@example.com",
            "Lena",
            None,
            Some("lena's password"),
        )
        .await
        .unwrap()
        .id;
        let with_password = auth::sign_in(
            db,
            "lena.marsh@example.com",
            "lena's password",
            auth::tests::now(),
        )
        .await
        .unwrap()
        .unwrap();
        let through_provider = through_provider(db, "sub-lena", "lena.marsh@example.com").await;
        (ada, lena, with_password, through_provider)
    }

    #[sqlx::test]
    async fn unlinking_an_identity_ends_the_sessions_opened_through_it(db: PgPool) {
        let (ada, lena, with_password, through) = lena_signed_in_both_ways(&db).await;
        unlink_identity(&db, &Grant::command_line(), ada, lena)
            .await
            .unwrap();
        assert!(!auth::tests::works(&db, &through).await);
        assert!(auth::tests::works(&db, &with_password).await);
        assert!(!listed(&list(&db).await.unwrap(), lena).has_linked_identity);
        assert!(matches!(
            unlink_identity(&db, &Grant::command_line(), ada, lena).await,
            Err(Error::Rule(_))
        ));
    }

    #[sqlx::test]
    async fn removing_a_local_password_ends_the_sessions_opened_with_it(db: PgPool) {
        let (ada, lena, with_password, through) = lena_signed_in_both_ways(&db).await;
        remove_local_password(&db, &Grant::command_line(), ada, lena, Some(ISSUER))
            .await
            .unwrap();
        assert!(!auth::tests::works(&db, &with_password).await);
        assert!(auth::tests::works(&db, &through).await);
        assert!(!listed(&list(&db).await.unwrap(), lena).has_local_password);
        assert!(
            auth::sign_in(
                &db,
                "lena.marsh@example.com",
                "lena's password",
                auth::tests::now()
            )
            .await
            .unwrap()
            .is_none()
        );
        assert!(matches!(
            remove_local_password(&db, &Grant::command_line(), ada, lena, Some(ISSUER)).await,
            Err(Error::Rule(_))
        ));
    }

    /// Neither change may leave the agent without a sure way to sign in: a local password needs
    /// an identity linked at the identity provider configured now to be removed, and an identity
    /// needs a local password to be unlinked, since linking again depends on the provider.
    #[sqlx::test]
    async fn an_agent_keeps_a_way_to_sign_in(db: PgPool) {
        let cli = Grant::command_line();
        let (ada, lena, _, _) = lena_signed_in_both_ways(&db).await;
        let bo = add(&db, &cli, "bo@helpdesk.test", "Bo", None, None)
            .await
            .unwrap()
            .id;
        assert!(matches!(
            remove_local_password(&db, &cli, ada, bo, Some(ISSUER)).await,
            Err(Error::Rule(_))
        ));
        let elsewhere = Some("https://login.example.com/realms/other");
        for provider in [None, elsewhere] {
            assert!(matches!(
                remove_local_password(&db, &cli, ada, lena, provider).await,
                Err(Error::Rule(_))
            ));
        }
        remove_local_password(&db, &cli, ada, lena, Some(ISSUER))
            .await
            .unwrap();
        assert!(matches!(
            unlink_identity(&db, &cli, ada, lena).await,
            Err(Error::Rule(_))
        ));
        assert!(listed(&list(&db).await.unwrap(), lena).has_linked_identity);
        // With a password again, she can be unlinked; she links again by her verified address at
        // her next sign-in.
        reset_password(&db, &cli, lena, Some("lena's new password"))
            .await
            .unwrap();
        unlink_identity(&db, &cli, ada, lena).await.unwrap();
        through_provider(&db, "sub-lena", "lena.marsh@example.com").await;
        assert!(listed(&list(&db).await.unwrap(), lena).has_linked_identity);
    }

    /// The rules for acting on an agent: managing agents, every permission of their role, only
    /// an Administrator on an Administrator; and nobody on themselves.
    #[sqlx::test]
    async fn sign_in_is_administered_under_the_rules_for_acting_on_an_agent(db: PgPool) {
        let cli = Grant::command_line();
        let (ada, lena, _, _) = lena_signed_in_both_ways(&db).await;
        let workers = roles::create(&db, &cli, "Workers", &[Permission::WorkTickets])
            .await
            .unwrap();
        let piet = add(
            &db,
            &cli,
            "piet@example.com",
            "Piet",
            Some(workers),
            Some("piet's password"),
        )
        .await
        .unwrap()
        .id;
        through_provider(&db, "sub-piet", "piet@example.com").await;
        let manager = grant(&[Permission::ManageAgents, Permission::WorkTickets]);
        let manager_id = add(&db, &cli, "max@helpdesk.test", "Max", Some(workers), None)
            .await
            .unwrap()
            .id;

        // Lena's role, the default, allows replying, which the manager does not hold.
        assert!(matches!(
            unlink_identity(&db, &manager, manager_id, lena).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            remove_local_password(&db, &manager, manager_id, lena, Some(ISSUER)).await,
            Err(Error::Forbidden(_))
        ));
        let worker = grant(&[Permission::WorkTickets]);
        assert!(matches!(
            unlink_identity(&db, &worker, manager_id, piet).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            remove_local_password(&db, &worker, manager_id, piet, Some(ISSUER)).await,
            Err(Error::Forbidden(_))
        ));
        // Only an Administrator acts on an Administrator.
        assert!(matches!(
            unlink_identity(&db, &manager, manager_id, ada).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            remove_local_password(&db, &manager, manager_id, ada, Some(ISSUER)).await,
            Err(Error::Forbidden(_))
        ));
        assert!(matches!(
            unlink_identity(&db, &cli, ada, Uuid::new_v4()).await,
            Err(Error::NotFound(_))
        ));
        // Not on oneself: another agent who manages agents does it.
        assert!(matches!(
            unlink_identity(&db, &cli, lena, lena).await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            remove_local_password(&db, &cli, lena, lena, Some(ISSUER)).await,
            Err(Error::Rule(_))
        ));

        remove_local_password(&db, &manager, manager_id, piet, Some(ISSUER))
            .await
            .unwrap();
        reset_password(&db, &manager, piet, Some("piet's new password"))
            .await
            .unwrap();
        unlink_identity(&db, &manager, manager_id, piet)
            .await
            .unwrap();
        assert!(matches!(
            unlink_identity(&db, &cli, ada, lena).await,
            Ok(())
        ));
    }

    /// The database ends the sessions of a way to sign in that is taken away, however it is.
    #[sqlx::test]
    async fn the_database_ends_the_sessions_of_a_way_to_sign_in_taken_away(db: PgPool) {
        let (_, lena, with_password, through) = lena_signed_in_both_ways(&db).await;
        sqlx::query("DELETE FROM agent_identities WHERE agent_id = $1")
            .bind(lena)
            .execute(&db)
            .await
            .unwrap();
        assert!(!auth::tests::works(&db, &through).await);
        assert!(auth::tests::works(&db, &with_password).await);

        let through = through_provider(&db, "sub-lena", "lena.marsh@example.com").await;
        sqlx::query("UPDATE agents SET password_hash = NULL WHERE id = $1")
            .bind(lena)
            .execute(&db)
            .await
            .unwrap();
        assert!(!auth::tests::works(&db, &with_password).await);
        assert!(auth::tests::works(&db, &through).await);
    }

    #[sqlx::test]
    async fn a_linked_agents_name_and_email_are_not_edited(db: PgPool) {
        let cli = Grant::command_line();
        add(&db, &cli, "ada@helpdesk.test", "Ada", None, None)
            .await
            .unwrap();
        let bo = add(&db, &cli, "bo@example.com", "Bo", None, None)
            .await
            .unwrap()
            .id;
        let lena = add(&db, &cli, "lena.marsh@example.com", "Lena", None, None)
            .await
            .unwrap()
            .id;

        edit(&db, &cli, bo, " Bo.Lund@Example.com ", " Bo Lund ")
            .await
            .unwrap();
        let bo_now = list(&db).await.unwrap().into_iter().find(|a| a.id == bo);
        let bo_now = bo_now.unwrap();
        assert_eq!(
            (bo_now.email.as_str(), bo_now.name.as_str()),
            ("bo.lund@example.com", "Bo Lund")
        );
        assert!(matches!(
            edit(&db, &cli, bo, "ada@helpdesk.test", "Bo Lund").await,
            Err(Error::Rule(_))
        ));
        assert!(matches!(
            edit(
                &db,
                &grant(&[Permission::WorkTickets]),
                bo,
                "bo@example.com",
                "Bo"
            )
            .await,
            Err(Error::Forbidden(_))
        ));

        let at_provider = crate::identities::Identity {
            issuer: "https://login.example.com/realms/staff".to_owned(),
            subject: "sub-lena".to_owned(),
            email: Some("lena.marsh@example.com".to_owned()),
            email_verified: true,
            name: Some("Lena Marsh".to_owned()),
            authorized_group: crate::identities::AuthorizedGroup::NotConfigured,
            id_token: None,
        };
        crate::identities::sign_in(&db, &at_provider, crate::auth::tests::now())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            edit(&db, &cli, lena, "lena.marsh@example.com", "Lena M.").await,
            Err(Error::Rule(_))
        ));
    }
}
