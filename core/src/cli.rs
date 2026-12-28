//! Administrative commands run from the command line.

use std::io::Write;
use std::path::PathBuf;

use anyhow::Context;
use clap::Subcommand;
use sqlx::PgPool;
use uuid::Uuid;

use crate::agents;
use crate::clock::Clock;
use crate::roles::{self, Grant, Permission};

#[derive(Subcommand)]
pub enum CustomerCommand {
    /// Add a customer, optionally with the mail domains that identify its requesters.
    Add {
        /// The customer's name.
        name: String,
        /// A mail domain of the customer's requesters; repeat for several.
        #[arg(long = "domain")]
        domains: Vec<String>,
        /// Mark this customer as the help desk's own organization (only one can be).
        #[arg(long)]
        help_desk: bool,
    },
    /// List customers.
    List,
}

pub async fn customer(db: &PgPool, command: CustomerCommand) -> anyhow::Result<()> {
    match command {
        CustomerCommand::Add {
            name,
            domains,
            help_desk,
        } => {
            let mut tx = db.begin().await?;
            let id = Uuid::new_v4();
            sqlx::query("INSERT INTO customers (id, name, is_help_desk) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(name.trim())
                .bind(help_desk)
                .execute(&mut *tx)
                .await
                .context("adding the customer (is there already a help desk customer?)")?;
            if help_desk {
                crate::catalog::help_desk_uses_every_service(&mut tx, id)
                    .await
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
            }
            for domain in &domains {
                sqlx::query("INSERT INTO customer_domains (domain, customer_id) VALUES ($1, $2)")
                    .bind(domain.trim().to_lowercase())
                    .bind(id)
                    .execute(&mut *tx)
                    .await
                    .with_context(|| format!("registering domain {domain}"))?;
            }
            tx.commit().await?;
            println!("{id}");
            Ok(())
        }
        CustomerCommand::List => {
            let rows: Vec<(Uuid, String, bool, Option<String>)> = sqlx::query_as(
                "SELECT c.id, c.name, c.is_help_desk, string_agg(d.domain, ', ' ORDER BY d.domain)
                 FROM customers c LEFT JOIN customer_domains d ON d.customer_id = c.id
                 GROUP BY c.id ORDER BY c.name",
            )
            .fetch_all(db)
            .await?;
            for (id, name, help_desk, domains) in rows {
                let mark = if help_desk { " (help desk)" } else { "" };
                println!("{id}  {name}{mark}  {}", domains.unwrap_or_default());
            }
            Ok(())
        }
    }
}

#[derive(Subcommand)]
pub enum AgentCommand {
    /// Add an agent. The password is read from HD_AGENT_PASSWORD or HD_AGENT_PASSWORD_FILE, or
    /// generated and printed once when neither is set. Without --role, the very first agent gets
    /// the Administrator role and later ones the default role.
    Add {
        /// The agent's e-mail address, used to sign in.
        email: String,
        /// The agent's display name.
        #[arg(long)]
        name: String,
        /// The role's name.
        #[arg(long)]
        role: Option<String>,
        #[command(flatten)]
        password: crate::secret::AgentPassword,
    },
    /// List agents with their roles.
    List,
    /// Give an agent another role, such as Administrator.
    SetRole {
        /// The agent's e-mail address.
        email: String,
        /// The role's name.
        role: String,
    },
    /// Set an agent's password, from HD_AGENT_PASSWORD or HD_AGENT_PASSWORD_FILE or generated
    /// and printed once, and end the agent's sessions.
    SetPassword {
        /// The agent's e-mail address.
        email: String,
        #[command(flatten)]
        password: crate::secret::AgentPassword,
    },
    /// Deactivate an agent who left the help desk: they can no longer sign in, and their tickets
    /// that are not closed lose their assignee.
    Deactivate {
        /// The agent's e-mail address.
        email: String,
    },
    /// Let a deactivated agent sign in again.
    Reactivate {
        /// The agent's e-mail address.
        email: String,
    },
}

/// Runs an agent command. `add` and `set-password` generate and print a password when none is
/// given.
pub async fn agent(db: &PgPool, command: AgentCommand) -> anyhow::Result<()> {
    let fail = |e: crate::error::Error| anyhow::anyhow!("{e}");
    let cli = Grant::command_line();
    match command {
        AgentCommand::Add {
            email,
            name,
            role,
            password,
        } => {
            let password = password.read()?;
            let role = match role {
                Some(role) => Some(roles::id_by_name(db, &role).await.map_err(fail)?),
                None => None,
            };
            let added = agents::add(db, &cli, &email, &name, role, password.as_deref())
                .await
                .map_err(fail)?;
            println!("{}", added.id);
            if let Some(password) = added.generated_password {
                println!("password: {password}");
            }
        }
        AgentCommand::List => {
            for a in agents::list(db).await.map_err(fail)? {
                let state = if a.deactivated_at.is_some() {
                    "  (deactivated)"
                } else {
                    ""
                };
                println!("{}  {}  {}  {}{state}", a.id, a.name, a.email, a.role_name);
            }
        }
        AgentCommand::SetRole { email, role } => {
            let agent = agents::id_by_email(db, &email).await.map_err(fail)?;
            let role = roles::id_by_name(db, &role).await.map_err(fail)?;
            agents::set_role(db, &cli, agent, role)
                .await
                .map_err(fail)?;
        }
        AgentCommand::SetPassword { email, password } => {
            let password = password.read()?;
            let agent = agents::id_by_email(db, &email).await.map_err(fail)?;
            if let Some(generated) = agents::reset_password(db, &cli, agent, password.as_deref())
                .await
                .map_err(fail)?
            {
                println!("password: {generated}");
            }
        }
        AgentCommand::Deactivate { email } => {
            let agent = agents::id_by_email(db, &email).await.map_err(fail)?;
            let unassigned = agents::deactivate(db, &Clock::system(), &cli, None, agent)
                .await
                .map_err(fail)?;
            println!("deactivated; {unassigned} ticket(s) lost their assignee");
        }
        AgentCommand::Reactivate { email } => {
            let agent = agents::id_by_email(db, &email).await.map_err(fail)?;
            agents::reactivate(db, &cli, agent).await.map_err(fail)?;
        }
    }
    Ok(())
}

const LOCAL_SIGN_IN_HELP: &str = "\
Local sign-in is on until switched off. Switching it off ends every session opened with a local
password and keeps those opened through the identity provider; the sign-in page then offers only
the identity provider. It is refused while no identity provider is configured: run the command
with the core's environment (HD_OIDC_ISSUER, HD_OIDC_CLIENT_ID, HD_OIDC_CLIENT_SECRET or
HD_OIDC_CLIENT_SECRET_FILE, HD_PUBLIC_URL), such as inside the core's container.

Switching it on needs nothing but the database. When the identity provider cannot be reached
while local sign-in is off:

  hd sign-in local on
  hd agent set-password <e-mail>     # generated and printed, or from HD_AGENT_PASSWORD

and that agent signs in with the password.";

const EMAIL_LINK_HELP: &str = "\
The e-mail link is on until switched off. Switching it off voids the links sent and not yet
followed and ends every portal session opened with one, keeping those opened through the identity
provider for requesters; the portal's sign-in page then offers only that provider, and the core
refuses links. It is refused while no identity provider for requesters is configured: run the
command with the core's environment (HD_PORTAL_OIDC_ISSUER, HD_PORTAL_OIDC_CLIENT_ID,
HD_PORTAL_OIDC_CLIENT_SECRET or HD_PORTAL_OIDC_CLIENT_SECRET_FILE, HD_PUBLIC_URL), such as inside
the core's container.

Should the identity provider for requesters later be gone from the core's configuration, requesters
sign in with e-mail links all the same, and the core's log says so at every start; the switch
stays off, for when a provider is configured again. Run with the core's environment too, the
command without on or off says so as well. When the provider cannot be reached:

  hd sign-in email-link on

and requesters ask for links again.";

const SIGN_IN_CHECK_HELP: &str = "\
Reads the identity provider's configuration and keys from <issuer>/.well-known/openid-configuration
as a sign-in does, then asks its token endpoint, with the client id and secret, to exchange a code
it never issued: a provider that checks the client first, as Keycloak does, and accepts it refuses
only the code (invalid_grant); with other providers, sign in once to confirm. It needs
no database, and fails, exiting with 1, when the provider cannot be reached, answers for another
issuer or for none, rejects the client, or answers in a way that says neither; also when no
identity provider is configured. The secret is never shown. The provider may log the code it
refused as a failed sign-in.

Not checked: that the provider accepts the redirect URI, and what its ID tokens hold (the e-mail,
whether it is verified, the authorized group's claim); signing in once shows those.";

#[derive(Subcommand)]
pub enum SignInCommand {
    /// Show whether agents can sign in with a local password, or switch it on or off (--help
    /// says how to recover when the identity provider cannot be reached).
    #[command(after_long_help = LOCAL_SIGN_IN_HELP)]
    Local {
        #[command(subcommand)]
        switch: Option<LocalSignIn>,
    },
    /// Show whether requesters can sign in to the portal with a link sent by e-mail, or switch it
    /// on or off (off only with an identity provider for requesters).
    #[command(name = "email-link", after_long_help = EMAIL_LINK_HELP)]
    EmailLink {
        /// Read to say whether links work while the switch is off.
        #[command(flatten)]
        provider: Box<PortalIdentityProviderArgs>,
        #[command(subcommand)]
        switch: Option<EmailLinkSwitch>,
    },
    /// Check that the configured identity provider answers and accepts the client, before any
    /// agent signs in through it (needs no database).
    #[command(after_long_help = SIGN_IN_CHECK_HELP)]
    Check {
        #[command(flatten)]
        provider: Box<IdentityProviderArgs>,
    },
}

#[derive(Subcommand)]
pub enum LocalSignIn {
    /// Let agents sign in with their local password again.
    On,
    /// Agents sign in only through the identity provider; every session opened with a local
    /// password ends. Refused while no identity provider is configured.
    Off {
        #[command(flatten)]
        provider: Box<IdentityProviderArgs>,
    },
}

#[derive(Subcommand)]
pub enum EmailLinkSwitch {
    /// Let requesters sign in to the portal with a link sent by e-mail again.
    On,
    /// Requesters sign in to the portal only through the identity provider for requesters; the
    /// links not yet followed are void, and every session opened with one ends. Refused while no
    /// identity provider for requesters is configured.
    Off {
        #[command(flatten)]
        provider: Box<PortalIdentityProviderArgs>,
    },
}

/// The identity provider for requesters' settings as `serve` takes them, with the core's public
/// URL they need.
#[derive(clap::Args, Debug)]
pub struct PortalIdentityProviderArgs {
    #[command(
        flatten,
        next_help_heading = "Identity provider for requesters (as for serve)"
    )]
    pub identity_provider: crate::oidc::PortalSettings,
    /// The core's public URL, as for serve.
    #[arg(long, env = "HD_PUBLIC_URL")]
    pub public_url: Option<String>,
}

impl PortalIdentityProviderArgs {
    /// The identity provider for requesters these settings configure, if any.
    fn config(self) -> anyhow::Result<Option<crate::oidc::Config>> {
        crate::oidc::Config::from_portal_settings(
            self.identity_provider,
            self.public_url.as_deref(),
        )
    }
}

/// The identity provider's settings as `serve` takes them, with the core's public URL they need.
#[derive(clap::Args, Debug)]
pub struct IdentityProviderArgs {
    #[command(flatten, next_help_heading = "Identity provider (as for serve)")]
    pub identity_provider: crate::oidc::Settings,
    /// The core's public URL, as for serve.
    #[arg(long, env = "HD_PUBLIC_URL")]
    pub public_url: Option<String>,
}

impl IdentityProviderArgs {
    /// The provider these settings configure, if any, checked as `serve` checks them.
    fn config(self) -> anyhow::Result<Option<crate::oidc::Config>> {
        crate::oidc::Config::from_settings(self.identity_provider, self.public_url.as_deref())
    }
}

pub async fn sign_in(
    db: &PgPool,
    command: SignInCommand,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let fail = |e: crate::error::Error| anyhow::anyhow!("{e}");
    let switch = match command {
        SignInCommand::Local { switch } => switch,
        SignInCommand::EmailLink { provider, switch } => {
            return email_link(db, *provider, switch, out).await;
        }
        SignInCommand::Check { provider } => return sign_in_check(*provider, out).await,
    };
    match switch {
        None => {
            let on = crate::local_sign_in::is_on(db).await.map_err(fail)?;
            writeln!(out, "local sign-in is {}", if on { "on" } else { "off" })?;
        }
        Some(LocalSignIn::On) => {
            crate::local_sign_in::switch_on(db).await.map_err(fail)?;
            writeln!(out, "local sign-in is on")?;
        }
        Some(LocalSignIn::Off { provider }) => {
            let config = provider.config()?;
            let ended = crate::local_sign_in::switch_off(db, config.is_some())
                .await
                .map_err(fail)?;
            let sessions = if ended == 1 { "session" } else { "sessions" };
            writeln!(
                out,
                "local sign-in is off; {ended} {sessions} opened with a local password ended"
            )?;
        }
    }
    Ok(())
}

/// `hd sign-in email-link`: shows whether requesters can sign in to the portal with an e-mail link,
/// or switches it.
async fn email_link(
    db: &PgPool,
    provider: PortalIdentityProviderArgs,
    switch: Option<EmailLinkSwitch>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let fail = |e: crate::error::Error| anyhow::anyhow!("{e}");
    match switch {
        None => {
            let on = crate::email_link::switched_on(db).await.map_err(fail)?;
            if on {
                writeln!(out, "the portal's e-mail link is on")?;
            } else if provider.config()?.is_some() {
                writeln!(out, "the portal's e-mail link is off")?;
            } else {
                writeln!(
                    out,
                    "the portal's e-mail link is switched off, but no identity provider for \
                     requesters is configured, so requesters sign in with e-mail links"
                )?;
            }
        }
        Some(EmailLinkSwitch::On) => {
            crate::email_link::switch_on(db).await.map_err(fail)?;
            writeln!(out, "the portal's e-mail link is on")?;
        }
        Some(EmailLinkSwitch::Off { provider }) => {
            let ended = crate::email_link::switch_off(db, provider.config()?.is_some())
                .await
                .map_err(fail)?;
            let sessions = if ended == 1 { "session" } else { "sessions" };
            writeln!(
                out,
                "the portal's e-mail link is off; {ended} {sessions} opened with an e-mail link \
                 ended"
            )?;
        }
    }
    Ok(())
}

/// `hd sign-in check`: whether the identity provider the settings configure answers and accepts
/// the client. Needs no database.
pub async fn sign_in_check(
    provider: IdentityProviderArgs,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    let Some(config) = provider.config()? else {
        anyhow::bail!(
            "no identity provider is configured, so there is nothing to check: set \
             HD_OIDC_ISSUER, HD_OIDC_CLIENT_ID, HD_OIDC_CLIENT_SECRET (or \
             HD_OIDC_CLIENT_SECRET_FILE) and HD_PUBLIC_URL as for serve, or run the command \
             where the core runs, such as in its container"
        );
    };
    let client_id = config.client_id.as_str().to_owned();
    let redirect = config.redirect.as_str().to_owned();
    let checked = crate::oidc::Provider::new(config)?.check().await?;
    writeln!(
        out,
        "issuer {}: configuration and keys read",
        checked.issuer
    )?;
    writeln!(
        out,
        "client {client_id}: accepted by {}",
        checked.token_endpoint
    )?;
    writeln!(
        out,
        "accepted holds for a provider that checks the client before the code, as Keycloak does; \
         with another, sign in once to confirm"
    )?;
    writeln!(
        out,
        "not checked: that the provider accepts the redirect URI {redirect}, and the claims its \
         ID tokens hold; sign in once to see those"
    )?;
    Ok(())
}

#[derive(Subcommand)]
pub enum RoleCommand {
    /// List roles with their permissions.
    List,
    /// List the permissions a role can hold.
    Permissions,
    /// Create a role.
    Add {
        /// The role's name.
        name: String,
        /// A permission, such as tickets.reply; repeat for several.
        #[arg(long = "permission")]
        permissions: Vec<String>,
    },
    /// Replace a role's permissions.
    Set {
        /// The role's name.
        name: String,
        /// A permission, such as tickets.reply; repeat for several, none for a role that only reads.
        #[arg(long = "permission")]
        permissions: Vec<String>,
    },
    /// Rename a role.
    Rename { name: String, new_name: String },
    /// Make a role the one new agents get when none is named.
    Default { name: String },
    /// Remove a role no agent has.
    Remove { name: String },
}

fn parse_permissions(names: &[String]) -> anyhow::Result<Vec<Permission>> {
    names
        .iter()
        .map(|name| {
            Permission::parse(name.trim()).ok_or_else(|| {
                anyhow::anyhow!("unknown permission {name:?}: see `hd role permissions`")
            })
        })
        .collect()
}

pub async fn role(db: &PgPool, command: RoleCommand) -> anyhow::Result<()> {
    let fail = |e: crate::error::Error| anyhow::anyhow!("{e}");
    let cli = Grant::command_line();
    match command {
        RoleCommand::List => {
            for r in roles::list(db).await.map_err(fail)? {
                let mut marks = Vec::new();
                if r.default {
                    marks.push("default");
                }
                let permissions = if r.administrator {
                    "every permission".to_owned()
                } else {
                    r.permissions
                        .iter()
                        .map(|p| p.as_str())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                let marks = if marks.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", marks.join(", "))
                };
                println!("{}{marks}  agents: {}  {permissions}", r.name, r.agents);
            }
        }
        RoleCommand::Permissions => {
            let width = Permission::ALL
                .iter()
                .map(|p| p.as_str().len())
                .max()
                .unwrap_or(0)
                + 2;
            for p in Permission::ALL {
                println!("{:<width$}{}", p.as_str(), p.doing());
            }
        }
        RoleCommand::Add { name, permissions } => {
            let permissions = parse_permissions(&permissions)?;
            let id = roles::create(db, &cli, &name, &permissions)
                .await
                .map_err(fail)?;
            println!("{id}");
        }
        RoleCommand::Set { name, permissions } => {
            let permissions = parse_permissions(&permissions)?;
            let id = roles::id_by_name(db, &name).await.map_err(fail)?;
            let current = roles::list(db).await.map_err(fail)?;
            let name = current
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.name.clone())
                .unwrap_or(name);
            roles::update(db, &cli, id, &name, &permissions)
                .await
                .map_err(fail)?;
        }
        RoleCommand::Rename { name, new_name } => {
            let id = roles::id_by_name(db, &name).await.map_err(fail)?;
            let current = roles::list(db).await.map_err(fail)?;
            let permissions = current
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.permissions.clone())
                .unwrap_or_default();
            roles::update(db, &cli, id, &new_name, &permissions)
                .await
                .map_err(fail)?;
        }
        RoleCommand::Default { name } => {
            let id = roles::id_by_name(db, &name).await.map_err(fail)?;
            roles::make_default(db, &cli, id).await.map_err(fail)?;
        }
        RoleCommand::Remove { name } => {
            let id = roles::id_by_name(db, &name).await.map_err(fail)?;
            roles::remove(db, &cli, id).await.map_err(fail)?;
        }
    }
    Ok(())
}

#[derive(Subcommand)]
pub enum AddonCommand {
    /// Register an add-on. Prints its token and event secret once: store them in the add-on.
    Add {
        /// A short name: lowercase letters, digits and dashes.
        name: String,
        /// The add-on's base URL; events are sent to <url>/events.
        #[arg(long)]
        url: String,
        /// An event kind the add-on receives; repeat for several.
        #[arg(long = "event")]
        events: Vec<String>,
        /// Something the add-on's token may do; repeat for several.
        #[arg(long = "scope")]
        scopes: Vec<String>,
    },
    /// List add-ons with their undelivered events.
    List,
    /// Switch an add-on on: its token works and its waiting events are delivered.
    Enable { name: String },
    /// Switch an add-on off: its token is refused and its events wait.
    Disable { name: String },
    /// Change the URL the core reaches an add-on at, for its events and live details; its
    /// undelivered events are retried there at once.
    SetUrl {
        name: String,
        /// The add-on's new base URL; events are sent to <url>/events.
        url: String,
    },
    /// Issue an add-on a new token and event secret, printed once as `add` prints them: the old
    /// token is refused from then on, and its undelivered events, retried at once, go out signed
    /// with the new event secret. Disable the add-on first, and enable it once it has them.
    NewToken { name: String },
}

/// The add-on's id, token and event secret, one per line: the lines the guides read the token and
/// event secret from, the same after `add` and `new-token`.
fn print_credentials(credentials: &crate::addons::Registered) {
    println!("{}", credentials.id);
    println!("token: {}", credentials.token);
    println!("event secret: {}", credentials.event_secret);
}

pub async fn addon(db: &PgPool, command: AddonCommand) -> anyhow::Result<()> {
    let fail = |e: crate::error::Error| anyhow::anyhow!("{e}");
    // The refusal of a name no add-on has, with the name and where the names are.
    let unknown = |name: &str| {
        let name = name.to_owned();
        move |e: crate::error::Error| match e {
            crate::error::Error::NotFound(_) => {
                anyhow::anyhow!("there is no add-on called {name} (`hd addon list` lists them)")
            }
            other => fail(other),
        }
    };
    match command {
        AddonCommand::Add {
            name,
            url,
            events,
            scopes,
        } => {
            let added = crate::addons::register(db, &name, &url, &events, &scopes)
                .await
                .map_err(fail)?;
            print_credentials(&added);
        }
        AddonCommand::List => {
            for a in crate::addons::list(db).await.map_err(fail)? {
                println!(
                    "{}  {}  {}  events: {}  scopes: {}  undelivered: {}",
                    a.name,
                    if a.enabled { "on" } else { "off" },
                    a.url,
                    a.events.join(","),
                    a.scopes.join(","),
                    a.pending
                );
            }
        }
        AddonCommand::Enable { name } => crate::addons::set_enabled(db, &name, true)
            .await
            .map_err(unknown(&name))?,
        AddonCommand::Disable { name } => crate::addons::set_enabled(db, &name, false)
            .await
            .map_err(unknown(&name))?,
        AddonCommand::SetUrl { name, url } => crate::addons::set_url(db, &name, &url)
            .await
            .map_err(unknown(&name))?,
        AddonCommand::NewToken { name } => {
            let issued = crate::addons::new_token(db, &name)
                .await
                .map_err(unknown(&name))?;
            print_credentials(&issued);
        }
    }
    Ok(())
}

/// The columns of the import files, shown by `hd import --help`.
pub const IMPORT_HELP: &str = "\
Each file is CSV in UTF-8 (Excel: \"CSV UTF-8\"), separated by commas or semicolons, with a
header row of these column names, in any order; only the required ones must be there. A filled
cell sets a value, an empty one leaves it as it is. An import never deletes, retires or
offboards anything, nor brings anything back. A file may also have an `error` column, as the
rows left out come back with: it is ignored, as are columns without a name whose cells are all
empty.

Customers file (--customers); a customer is recognised by its external reference, else by its
name, ignoring case:
  name                The customer's name (required column; required to create a customer).
  external_system     The system of an external reference, such as a monitoring tool.
  external_name       The name that system uses for the customer. With external_system, it
                      recognises the customer, or is added to it.
  legal_name          The legal name.
  tax_id              The tax identifier, such as a VAT number; it needs its country.
  tax_country         The country of the tax identifier: two letters of ISO 3166-1, such as IT.
  address             The postal address; it can span several lines.
  phone               A phone number.
  website             An http or https address; https:// is added when there is none.
  notes               Internal notes, seen only by agents; they replace the ones there.

Sites file (--sites); a site is recognised by its name within its customer, ignoring case:
  customer            The site's customer, by name.
  customer_external_system
  customer_external_name
                      Or by one of its external references, a system and a name in it.
                      A sites file has the customer column, these two, or all three.
  name                The site's name (required column and value).
  address             The site's address (required column; required to create a site).

Requesters file (--requesters); a requester is recognised by any of their e-mail addresses.
A row is about one requester of its customer who has not departed: a row with an address of
another customer's requester, of a departed requester, or of two requesters is left out. An
import moves, merges and brings back no one, and marks no one departed:
  customer            The requester's customer, by name.
  customer_external_system
  customer_external_name
                      Or by one of its external references, as in the sites file.
  email_addresses     The requester's e-mail addresses (required column and value), separated
                      by commas, semicolons, spaces or line ends; those the requester does not
                      have are added, none is taken away.
  name                The requester's name.
  phone_numbers       Phone numbers, separated by semicolons or line ends; those the requester
                      does not have are added.
  job_title           The job title.
  site                The requester's site, by name: one of the customer's that is not retired.
  notes               Internal notes, seen only by agents; they replace the ones there.

Assets file (--assets); an asset is recognised by its serial number within its customer, else
by its name, ignoring case. A row is about one asset entered by hand and not retired: a row
matching an asset an add-on is the source of, a retired asset, or two assets, is left out, as
is a row found by name whose asset has another serial number. An import replaces no serial
number, and never retires or brings back an asset:
  customer            The asset's customer, by name.
  customer_external_system
  customer_external_name
                      Or by one of its external references, as in the sites file.
  name                The asset's name (required column; required to create an asset).
  serial_number       The serial number.
  kind                The asset kind, by name: one of the list the help desk manages (required
                      column; required to create an asset).
  site                The asset's own site, by name: one of the customer's that is not retired.
  holder              The requester the asset is given to, by one of their e-mail addresses: a
                      requester of the customer who has not departed.

The files are taken customers first, then sites, then requesters, then assets, so that a row
can refer to something an earlier file creates. A row that breaks a rule is left out with its
reason, as are the sites, requesters and assets of a customer row left out, the requesters and
assets of a site row left out and the assets of a requester row left out; the rest is
imported. The rows left out are written to <kind>-left-out.csv, with the same
columns and an error column, ready to correct and import again; never over a file being
imported.";

/// Import customers, sites, requesters and assets from CSV files: shows what it would do, and
/// does it with --apply.
#[derive(clap::Args)]
#[command(after_long_help = IMPORT_HELP)]
pub struct ImportArgs {
    /// A customers file; `-` reads it from standard input.
    #[arg(long)]
    customers: Option<PathBuf>,
    /// A sites file; `-` reads it from standard input.
    #[arg(long)]
    sites: Option<PathBuf>,
    /// A requesters file; `-` reads it from standard input.
    #[arg(long)]
    requesters: Option<PathBuf>,
    /// An assets file; `-` reads it from standard input.
    #[arg(long)]
    assets: Option<PathBuf>,
    /// Import; without it nothing changes, and the command only shows what it would do.
    #[arg(long)]
    apply: bool,
    /// The folder the rows left out are written to (default: the folder of each file; none
    /// for a file read from standard input).
    #[arg(long, value_name = "DIR")]
    left_out: Option<PathBuf>,
}

pub async fn import(db: &PgPool, args: ImportArgs, out: &mut impl Write) -> anyhow::Result<()> {
    use crate::import::{File, Kind, Mode, Outcome};
    let mut files = Vec::new();
    let mut paths = Vec::new();
    for (kind, path) in [
        (Kind::Customers, args.customers),
        (Kind::Sites, args.sites),
        (Kind::Requesters, args.requesters),
        (Kind::Assets, args.assets),
    ] {
        let Some(path) = path else { continue };
        let content = if path.as_os_str() == "-" {
            let mut content = Vec::new();
            std::io::Read::read_to_end(&mut std::io::stdin(), &mut content)
                .context("reading standard input")?;
            content
        } else {
            std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?
        };
        files.push(File { kind, content });
        paths.push((kind, path));
    }
    if files.is_empty() {
        anyhow::bail!(
            "name a file to import: --customers, --sites, --requesters, --assets (see hd import \
             --help)"
        );
    }
    if paths.iter().filter(|(_, p)| p.as_os_str() == "-").count() > 1 {
        anyhow::bail!("only one file can be read from standard input");
    }
    // Where the rows left out of each file go, decided before anything is imported: never over
    // a file being imported, which may hold the corrections.
    let mut targets = Vec::new();
    for (kind, path) in &paths {
        let dir = match (&args.left_out, path.as_os_str() == "-") {
            (Some(dir), _) => dir.clone(),
            (None, false) => path
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .map_or_else(|| PathBuf::from("."), PathBuf::from),
            (None, true) => continue,
        };
        let target = dir.join(format!("{}-left-out.csv", kind.as_str()));
        if paths
            .iter()
            .any(|(_, input)| input.as_os_str() != "-" && same_file(input, &target))
        {
            anyhow::bail!(
                "the rows left out would be written over {}, a file being imported: \
                 rename that file, or pass --left-out with another folder",
                target.display()
            );
        }
        targets.push((*kind, target));
    }
    let mode = if args.apply {
        Mode::Apply
    } else {
        Mode::Preview
    };
    let report = crate::import::run(db, &Grant::command_line(), files, mode)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    for file in &report.files {
        let count = |outcome| file.rows.iter().filter(|r| r.outcome == outcome).count();
        let (would, did) = if report.applied {
            ("", "d")
        } else {
            ("to ", "")
        };
        writeln!(
            out,
            "{} file: {} {would}create{did}, {} {would}update{did}, {} unchanged, {} left out",
            file.kind.as_str(),
            count(Outcome::Create),
            count(Outcome::Update),
            count(Outcome::Unchanged),
            count(Outcome::LeftOut),
        )?;
        for row in &file.rows {
            let outcome = match row.outcome {
                Outcome::Create => "create",
                Outcome::Update => "update",
                Outcome::Unchanged => "unchanged",
                Outcome::LeftOut => "left out",
            };
            let detail = match (&row.reason, row.changes.is_empty()) {
                (Some(why), _) => format!(": {why}"),
                (None, false) => format!(" ({})", row.changes.join(", ")),
                (None, true) => String::new(),
            };
            writeln!(
                out,
                "  line {}  {outcome:<9}  {}{detail}",
                row.line, row.label
            )?;
        }
        let Some(left_out) = &file.left_out else {
            continue;
        };
        match targets.iter().find(|(kind, _)| *kind == file.kind) {
            Some((_, written)) => {
                std::fs::write(written, left_out)
                    .with_context(|| format!("writing {}", written.display()))?;
                writeln!(out, "  rows left out written to {}", written.display())?;
            }
            None => writeln!(
                out,
                "  pass --left-out DIR to get the rows left out as a file"
            )?,
        }
    }
    if report.applied {
        writeln!(out, "Imported.")?;
    } else {
        writeln!(out, "Nothing changed: run again with --apply to import.")?;
    }
    Ok(())
}

/// Whether two paths name the same file; a file that does not exist yet is compared by its
/// folder and name.
fn same_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    fn resolved(path: &std::path::Path) -> Option<PathBuf> {
        if let Ok(path) = path.canonicalize() {
            return Some(path);
        }
        let dir = match path.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(dir) => dir.canonicalize().ok()?,
            None => std::env::current_dir().ok()?.canonicalize().ok()?,
        };
        Some(dir.join(path.file_name()?))
    }
    match (resolved(a), resolved(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::customer_access::CustomerAccess;

    #[test]
    fn the_import_help_describes_every_column() {
        for column in crate::import::CUSTOMER_COLUMNS
            .iter()
            .chain(crate::import::SITE_COLUMNS)
            .chain(crate::import::REQUESTER_COLUMNS)
            .chain(crate::import::ASSET_COLUMNS)
        {
            assert!(
                IMPORT_HELP
                    .lines()
                    .any(|l| l.starts_with("  ") && l.split_whitespace().next() == Some(column)),
                "{column} is not described"
            );
        }
    }

    /// The identity provider's settings as the deployment gives them: none, some, or all.
    fn provider_settings(given: &[&str]) -> IdentityProviderArgs {
        let has = |name: &str| given.contains(&name);
        let identity_provider = crate::oidc::Settings {
            issuer: has("issuer").then(|| "https://login.example.com/realms/staff".to_owned()),
            client_id: has("client_id").then(|| "helpdesk".to_owned()),
            client_secret: if has("client_secret") {
                crate::secret::OidcClientSecret::given("invented-secret")
            } else {
                Default::default()
            },
            label: None,
            authorized_group: None,
            group_claim: "groups".to_owned(),
        };
        let public_url = has("public_url").then(|| "https://helpdesk.example.com".to_owned());
        IdentityProviderArgs {
            identity_provider,
            public_url,
        }
    }

    fn off(given: &[&str]) -> SignInCommand {
        SignInCommand::Local {
            switch: Some(LocalSignIn::Off {
                provider: Box::new(provider_settings(given)),
            }),
        }
    }

    async fn run_sign_in(db: &PgPool, command: SignInCommand) -> anyhow::Result<String> {
        let mut out = Vec::new();
        sign_in(db, command, &mut out).await?;
        Ok(String::from_utf8(out).unwrap())
    }

    const ALL: &[&str] = &["issuer", "client_id", "client_secret", "public_url"];

    #[sqlx::test]
    async fn local_sign_in_is_switched_off_and_on_from_the_command_line(db: PgPool) {
        let status = || SignInCommand::Local { switch: None };
        let shown = run_sign_in(&db, status()).await.unwrap();
        assert_eq!(shown, "local sign-in is on\n");

        let agent = crate::testing::agent(&db, "ada@northgate.test").await;
        for opened_with in [
            crate::auth::OpenedWith::Password,
            crate::auth::OpenedWith::OpenIdConnect,
        ] {
            crate::auth::open_session(&db, agent, opened_with, None, crate::auth::tests::now())
                .await
                .unwrap();
        }
        let shown = run_sign_in(&db, off(ALL)).await.unwrap();
        assert_eq!(
            shown,
            "local sign-in is off; 1 session opened with a local password ended\n"
        );
        let shown = run_sign_in(&db, status()).await.unwrap();
        assert_eq!(shown, "local sign-in is off\n");

        let on = SignInCommand::Local {
            switch: Some(LocalSignIn::On),
        };
        let shown = run_sign_in(&db, on).await.unwrap();
        assert_eq!(shown, "local sign-in is on\n");
        assert!(crate::local_sign_in::is_on(&db).await.unwrap());
    }

    #[sqlx::test]
    async fn the_command_line_keeps_local_sign_in_on_without_an_identity_provider(db: PgPool) {
        let why = run_sign_in(&db, off(&[])).await.unwrap_err().to_string();
        assert!(why.contains("no identity provider is configured"), "{why}");
        // One configured in part is no identity provider either, and the message says what is
        // missing.
        let why = run_sign_in(&db, off(&["issuer", "client_id", "client_secret"]))
            .await
            .unwrap_err()
            .to_string();
        assert!(why.contains("HD_PUBLIC_URL"), "{why}");
        assert!(crate::local_sign_in::is_on(&db).await.unwrap());
    }

    /// The identity provider for requesters' settings as the deployment gives them: none, some,
    /// or all.
    fn portal_provider_settings(given: &[&str]) -> PortalIdentityProviderArgs {
        let has = |name: &str| given.contains(&name);
        let identity_provider = crate::oidc::PortalSettings {
            issuer: has("issuer").then(|| "https://login.example.com/realms/customers".to_owned()),
            client_id: has("client_id").then(|| "portal".to_owned()),
            client_secret: if has("client_secret") {
                crate::secret::PortalOidcClientSecret::given("invented-secret")
            } else {
                Default::default()
            },
            label: None,
            authorized_group: None,
            group_claim: "groups".to_owned(),
        };
        let public_url = has("public_url").then(|| "https://helpdesk.example.com".to_owned());
        PortalIdentityProviderArgs {
            identity_provider,
            public_url,
        }
    }

    fn email_link_off(given: &[&str]) -> SignInCommand {
        SignInCommand::EmailLink {
            provider: Box::new(portal_provider_settings(&[])),
            switch: Some(EmailLinkSwitch::Off {
                provider: Box::new(portal_provider_settings(given)),
            }),
        }
    }

    /// `hd sign-in email-link`, with the provider's settings `given`, or `on`.
    fn email_link(given: &[&str], switch: Option<EmailLinkSwitch>) -> SignInCommand {
        SignInCommand::EmailLink {
            provider: Box::new(portal_provider_settings(given)),
            switch,
        }
    }

    /// Brightfield's requester Ada, signed in to the portal with a link: her session's token.
    async fn ada_by_link(db: &PgPool) -> String {
        let brightfield = crate::testing::customer(db, "Brightfield").await;
        let ada = crate::testing::requester(db, brightfield, "ada@brightfield.test").await;
        let now = crate::auth::tests::now();
        crate::portal::open_session(db, ada, "ada@brightfield.test", now)
            .await
            .unwrap()
    }

    /// Whether the portal session `token` is open, as the portal sees it.
    async fn signed_in(db: &PgPool, token: &str) -> bool {
        let limits = crate::auth::SessionLimits::for_tests();
        let activity = crate::auth::Activity::OwnRefresh;
        crate::portal::requester_for(db, token, &limits, activity)
            .await
            .unwrap()
            .is_some()
    }

    #[sqlx::test]
    async fn the_e_mail_link_is_switched_off_and_on_from_the_command_line(db: PgPool) {
        let status = || email_link(ALL, None);
        let shown = run_sign_in(&db, status()).await.unwrap();
        assert_eq!(shown, "the portal's e-mail link is on\n");
        let ada = ada_by_link(&db).await;
        assert!(signed_in(&db, &ada).await);

        let shown = run_sign_in(&db, email_link_off(ALL)).await.unwrap();
        assert_eq!(
            shown,
            "the portal's e-mail link is off; 1 session opened with an e-mail link ended\n"
        );
        assert!(!signed_in(&db, &ada).await);
        let shown = run_sign_in(&db, status()).await.unwrap();
        assert_eq!(shown, "the portal's e-mail link is off\n");
        // Agents' local sign-in is another switch.
        let shown = run_sign_in(&db, SignInCommand::Local { switch: None }).await;
        assert_eq!(shown.unwrap(), "local sign-in is on\n");

        let shown = run_sign_in(&db, email_link(&[], Some(EmailLinkSwitch::On)))
            .await
            .unwrap();
        assert_eq!(shown, "the portal's e-mail link is on\n");
        let shown = run_sign_in(&db, status()).await.unwrap();
        assert_eq!(shown, "the portal's e-mail link is on\n");
    }

    #[sqlx::test]
    async fn the_command_line_keeps_the_e_mail_link_on_without_a_provider_for_requesters(
        db: PgPool,
    ) {
        let ada = ada_by_link(&db).await;
        let why = run_sign_in(&db, email_link_off(&[]))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            why.contains("no identity provider for requesters is configured"),
            "{why}"
        );
        // One configured in part is no identity provider either, and the message says what is
        // missing; the agents' provider does not count.
        let why = run_sign_in(
            &db,
            email_link_off(&["issuer", "client_secret", "public_url"]),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(why.contains("HD_PORTAL_OIDC_CLIENT_ID"), "{why}");
        let shown = run_sign_in(&db, email_link(&[], None)).await;
        assert_eq!(shown.unwrap(), "the portal's e-mail link is on\n");
        assert!(signed_in(&db, &ada).await);
    }

    /// Switched off, and the provider for requesters since gone from the core's configuration, the
    /// e-mail link is said to be switched off but working, as the portal and Administration have it.
    #[sqlx::test]
    async fn the_command_line_says_links_work_while_switched_off_without_a_provider(db: PgPool) {
        run_sign_in(&db, email_link_off(ALL)).await.unwrap();
        let shown = run_sign_in(&db, email_link(ALL, None)).await.unwrap();
        assert_eq!(shown, "the portal's e-mail link is off\n");
        let shown = run_sign_in(&db, email_link(&[], None)).await.unwrap();
        assert_eq!(
            shown,
            "the portal's e-mail link is switched off, but no identity provider for requesters is \
             configured, so requesters sign in with e-mail links\n"
        );
    }

    /// What `hd sign-in check` prints, or the error `hd` would print, as main prints it.
    async fn run_check(identity_provider: crate::oidc::Settings, public_url: &str) -> String {
        let provider = IdentityProviderArgs {
            identity_provider,
            public_url: Some(public_url.to_owned()),
        };
        let mut out = Vec::new();
        let done = sign_in_check(provider, &mut out).await;
        let mut said = String::from_utf8(out).unwrap();
        if let Err(error) = done {
            said.push_str(&format!("Error: {error:?}"));
        }
        said
    }

    fn keycloak(secret: &str) -> crate::oidc::Settings {
        crate::oidc::keycloak::settings(crate::oidc::keycloak::ISSUER, "hd-core", secret)
    }

    #[tokio::test]
    async fn the_sign_in_check_says_when_no_identity_provider_is_configured() {
        let mut out = Vec::new();
        let error = sign_in_check(provider_settings(&[]), &mut out)
            .await
            .unwrap_err();
        let error = error.to_string();
        assert!(
            error.contains("no identity provider is configured"),
            "{error}"
        );
        assert!(error.contains("HD_OIDC_ISSUER"), "{error}");
        assert!(out.is_empty());
        // One configured in part says what is missing, as serve does.
        let some = provider_settings(&["issuer", "client_id", "client_secret"]);
        let error = sign_in_check(some, &mut out).await.unwrap_err();
        assert!(error.to_string().contains("HD_PUBLIC_URL"), "{error}");
    }

    #[tokio::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn the_sign_in_check_reports_keycloak_and_the_client_it_accepts() {
        let said = run_check(
            keycloak(crate::oidc::keycloak::SECRET),
            "http://127.0.0.1:8080",
        )
        .await;
        assert_eq!(
            said,
            "issuer http://127.0.0.1:25080/realms/helpdesk: configuration and keys read\n\
             client hd-core: accepted by \
             http://127.0.0.1:25080/realms/helpdesk/protocol/openid-connect/token\n\
             accepted holds for a provider that checks the client before the code, as Keycloak \
             does; with another, sign in once to confirm\n\
             not checked: that the provider accepts the redirect URI \
             http://127.0.0.1:8080/api/session/identity-provider/callback, and the claims its \
             ID tokens hold; sign in once to see those\n"
        );
        assert!(!said.contains("dev-only-client-secret"));
    }

    #[tokio::test]
    #[ignore = "needs the development Keycloak (podman compose up -d keycloak)"]
    async fn the_sign_in_check_fails_on_a_rejected_client_without_showing_the_secret() {
        let said = run_check(keycloak("invented-wrong-secret"), "http://127.0.0.1:8080").await;
        assert!(
            said.starts_with("Error: the identity provider rejected the client hd-core"),
            "{said}"
        );
        assert!(!said.contains("invented-wrong-secret"), "{said}");
    }

    #[sqlx::test]
    async fn the_rows_left_out_are_never_written_over_a_file_imported(db: PgPool) {
        let dir = std::env::temp_dir().join(format!("hd-import-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let corrected = dir.join("customers-left-out.csv");
        let content = "name,tax_country,error\nHarbor Lane,ITA,an old reason\n";
        std::fs::write(&corrected, content).unwrap();
        for left_out in [None, Some(dir.clone())] {
            let args = ImportArgs {
                customers: Some(corrected.clone()),
                sites: None,
                requesters: None,
                assets: None,
                apply: true,
                left_out,
            };
            let why = import(&db, args, &mut Vec::new())
                .await
                .unwrap_err()
                .to_string();
            assert!(why.contains("--left-out"), "{why}");
        }
        assert_eq!(std::fs::read_to_string(&corrected).unwrap(), content);
        assert!(
            crate::customers::list(&db, &CustomerAccess::All)
                .await
                .unwrap()
                .is_empty()
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[sqlx::test]
    async fn an_import_is_previewed_then_applied_from_the_command_line(db: PgPool) {
        let dir = std::env::temp_dir().join(format!("hd-import-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let customers = dir.join("customers.csv");
        std::fs::write(
            &customers,
            "name;tax_country\nBrightfield;\nHarbor Lane;ITA\n",
        )
        .unwrap();
        let sites = dir.join("sites.csv");
        std::fs::write(
            &sites,
            "customer,name,address\nBrightfield,Lab,Via del Glicine 3\n",
        )
        .unwrap();
        let args = |apply| ImportArgs {
            customers: Some(customers.clone()),
            sites: Some(sites.clone()),
            requesters: None,
            assets: None,
            apply,
            left_out: None,
        };

        let mut out = Vec::new();
        import(&db, args(false), &mut out).await.unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("line 2  create     Brightfield"), "{shown}");
        assert!(
            shown.contains("line 3  left out   Harbor Lane: "),
            "{shown}"
        );
        assert!(shown.contains("--apply"), "{shown}");
        assert!(
            crate::customers::list(&db, &CustomerAccess::All)
                .await
                .unwrap()
                .is_empty()
        );
        let left_out = std::fs::read_to_string(dir.join("customers-left-out.csv")).unwrap();
        assert!(
            left_out.starts_with("name;tax_country;error\r\nHarbor Lane;ITA;"),
            "{left_out}"
        );
        assert!(!dir.join("sites-left-out.csv").exists());

        let mut out = Vec::new();
        import(&db, args(true), &mut out).await.unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains("Imported"), "{shown}");
        let names: Vec<String> = crate::customers::list(&db, &CustomerAccess::All)
            .await
            .unwrap()
            .into_iter()
            .map(|c| c.name)
            .collect();
        assert_eq!(names, ["Brightfield"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[sqlx::test]
    async fn requesters_are_imported_from_the_command_line(db: PgPool) {
        let dir = std::env::temp_dir().join(format!("hd-import-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let customers = dir.join("customers.csv");
        std::fs::write(&customers, "name\nBrightfield\n").unwrap();
        let requesters = dir.join("requesters.csv");
        std::fs::write(
            &requesters,
            "customer;email_addresses;name\n\
             Brightfield;ada@brightfield.test;Ada Ferrini\n\
             Nowhere;bo@nowhere.test;Bo Vale\n",
        )
        .unwrap();
        let args = ImportArgs {
            customers: Some(customers),
            sites: None,
            requesters: Some(requesters),
            assets: None,
            apply: true,
            left_out: None,
        };

        let mut out = Vec::new();
        import(&db, args, &mut out).await.unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(
            shown.contains("requesters file: 1 created, 0 updated, 0 unchanged, 1 left out"),
            "{shown}"
        );
        assert!(
            shown.contains("line 2  create     Brightfield / Ada Ferrini (ada@brightfield.test)"),
            "{shown}"
        );
        let left_out = std::fs::read_to_string(dir.join("requesters-left-out.csv")).unwrap();
        assert!(
            left_out.starts_with(
                "customer;email_addresses;name;error\r\nNowhere;bo@nowhere.test;Bo Vale;"
            ),
            "{left_out}"
        );
        let brightfield = crate::customers::list(&db, &CustomerAccess::All)
            .await
            .unwrap()[0]
            .id;
        let shown = crate::customers::detail(&db, brightfield).await.unwrap();
        assert_eq!(shown.requester_list[0].addresses, ["ada@brightfield.test"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[sqlx::test]
    async fn assets_are_imported_from_the_command_line(db: PgPool) {
        crate::testing::asset_kind(&db, "Laptop").await;
        let dir = std::env::temp_dir().join(format!("hd-import-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let customers = dir.join("customers.csv");
        std::fs::write(&customers, "name\nBrightfield\n").unwrap();
        let assets = dir.join("assets.csv");
        std::fs::write(
            &assets,
            "customer;name;serial_number;kind\n\
             Brightfield;PC-0042;SN-0042;laptop\n\
             Brightfield;PC-0043;;Tablet\n",
        )
        .unwrap();
        let args = ImportArgs {
            customers: Some(customers),
            sites: None,
            requesters: None,
            assets: Some(assets),
            apply: true,
            left_out: None,
        };

        let mut out = Vec::new();
        import(&db, args, &mut out).await.unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(
            shown.contains("assets file: 1 created, 0 updated, 0 unchanged, 1 left out"),
            "{shown}"
        );
        assert!(
            shown.contains("line 2  create     Brightfield / PC-0042 (SN-0042)"),
            "{shown}"
        );
        let left_out = std::fs::read_to_string(dir.join("assets-left-out.csv")).unwrap();
        assert!(
            left_out.starts_with(
                "customer;name;serial_number;kind;error\r\nBrightfield;PC-0043;;Tablet;there is no asset kind"
            ),
            "{left_out}"
        );
        let brightfield = crate::customers::list(&db, &CustomerAccess::All)
            .await
            .unwrap()[0]
            .id;
        let assets = crate::catalog::assets_of(&db, brightfield).await.unwrap();
        assert_eq!(
            assets
                .iter()
                .map(|a| (a.name.as_str(), a.kind.as_str()))
                .collect::<Vec<_>>(),
            [("PC-0042", "Laptop")]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
