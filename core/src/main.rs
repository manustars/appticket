use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use sqlx::postgres::PgPoolOptions;
use tracing_subscriber::EnvFilter;

mod addon_tickets;
mod addons;
mod advisory_locks;
mod agents;
mod announcements;
mod asset_kinds;
mod asset_link_proposals;
mod asset_states;
mod auth;
mod catalog;
mod cli;
mod clock;
mod conflicts;
mod customer_access;
mod customers;
mod database;
mod drafts;
mod email_link;
mod error;
mod external_references;
mod http;
mod http_client;
mod identities;
mod imap;
mod import;
mod key_requesters;
mod linked_addons;
mod live_details;
mod local_sign_in;
mod mail;
mod mail_status;
mod migrations;
mod name_lists;
mod oidc;
mod outbound;
mod parents;
mod portal;
mod portal_tickets;
mod postgres_version;
mod proposals;
mod remote_access;
mod requesters;
mod roles;
mod secret;
mod sentences;
mod sign_in_limits;
mod sites;
mod slas;
mod supplied_assets;
#[cfg(test)]
mod testing;
mod ticket_history;
mod tickets;
mod topics;
mod triage;
// The SLAs and their versions ask the calculator when a time ends, to refuse what it cannot
// count; nothing asks it yet how much working time lies between two instants: the deadlines of
// tickets (#490) will. Until then the build without tests sees that part unused; the expectation
// fails once nothing of it is, so that this goes when the last piece is called.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "all of it called from #490 on, tested by itself until then"
    )
)]
mod working_time;

#[derive(Parser)]
#[command(about = "Help desk core")]
struct Cli {
    #[command(flatten)]
    database: database::Settings,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Apply pending database migrations and serve the HTTP API.
    Serve {
        /// Address the HTTP API listens on.
        #[arg(long, env = "HD_LISTEN", default_value = "127.0.0.1:8080")]
        listen: SocketAddr,
        #[command(flatten)]
        imap_url: secret::ImapUrl,
        #[command(flatten)]
        smtp_url: Box<secret::SmtpUrl>,
        /// PEM file of extra certificate authorities to trust for the mail servers.
        #[arg(long, env = "HD_MAIL_CA_FILE")]
        mail_ca_file: Option<std::path::PathBuf>,
        /// The help desk's own address, which replies are sent from. Without it agents cannot
        /// reply.
        #[arg(long, env = "HD_MAIL_FROM")]
        mail_from: Option<String>,
        /// The display name that goes with HD_MAIL_FROM.
        #[arg(long, env = "HD_MAIL_FROM_NAME", default_value = "Help desk")]
        mail_from_name: String,
        /// Import the mail already in the mailbox on the first read. By default only mail that
        /// arrives after the first read becomes tickets.
        #[arg(long, env = "HD_IMAP_IMPORT_EXISTING")]
        imap_import_existing: bool,
        /// Seconds between two reads of the mailbox.
        #[arg(long, env = "HD_IMAP_POLL_SECONDS", default_value_t = 30)]
        imap_poll_seconds: u64,
        /// The largest message read whole, in bytes. A larger one is kept with its sender, its
        /// subject and a line saying that it was too large, without its body being downloaded.
        #[arg(long, env = "HD_MAIL_MAX_MESSAGE_BYTES",
            default_value_t = imap::DEFAULT_MAX_MESSAGE_BYTES,
            value_parser = imap::parse_max_message_bytes, allow_negative_numbers = true)]
        mail_max_message_bytes: u64,
        /// The built UI (`web/dist`) to serve next to the API. Without it only the API is
        /// served, as in development, where Vite serves the UI.
        #[arg(long, env = "HD_WEB_DIR")]
        web_dir: Option<PathBuf>,
        /// Other web sites that may show the help desk in a frame, as origins separated by commas
        /// (https://intranet.example.com). Without them none can.
        #[arg(long, env = "HD_FRAME_ANCESTORS", default_value = "", hide_default_value = true,
            value_parser = http::parse_frame_ancestors)]
        frame_ancestors: http::FrameAncestors,
        /// Failed sign-ins within the window, for an account or from an address, after which
        /// attempts are slowed: the next four wait 1, 2, 4 and 8 seconds, and attempts after
        /// those are refused until a window has passed since the last failure.
        #[arg(long, env = "HD_SIGN_IN_FAILURES", default_value_t = 5,
            value_parser = clap::value_parser!(u32).range(1..=100))]
        sign_in_failures: u32,
        /// Seconds over which failed sign-ins are counted, and that a refusal lasts.
        #[arg(long, env = "HD_SIGN_IN_WINDOW_SECONDS", default_value_t = 900,
            value_parser = clap::value_parser!(u64).range(1..=86_400))]
        sign_in_window_seconds: u64,
        /// Links to sign in to the portal sent within the window to addresses of one registered
        /// domain that lead to no requester yet, after which no more are sent to such addresses
        /// until the oldest has left the window. A requester's addresses are never counted.
        #[arg(long, env = "HD_SIGN_IN_LINKS_PER_DOMAIN",
            default_value_t = sign_in_limits::DEFAULT_LINKS_PER_DOMAIN,
            value_parser = clap::value_parser!(u32).range(1..=10_000))]
        sign_in_links_per_domain: u32,
        /// Reverse proxies, as addresses or networks separated by commas (192.0.2.10,
        /// 198.51.100.0/24), whose X-Forwarded-For gives the address a sign-in counts under.
        /// Without them the header is ignored and a sign-in counts under its connection's address.
        #[arg(long, env = "HD_TRUSTED_PROXIES", default_value = "", hide_default_value = true,
            value_parser = http::parse_proxies)]
        trusted_proxies: http::TrustedProxies,
        /// Minutes without the agent's activity after which their session ends (5 to 480, and
        /// not more than HD_SESSION_MAX_HOURS). The UI's own refreshes are no activity.
        #[arg(long, env = "HD_SESSION_IDLE_MINUTES", default_value_t = 60)]
        session_idle_minutes: u32,
        /// Hours after the sign-in at which a session ends, whatever the agent does (1 to 24).
        #[arg(long, env = "HD_SESSION_MAX_HOURS", default_value_t = 10)]
        session_max_hours: u32,
        /// The address agents open the help desk at, such as https://helpdesk.example.com:
        /// https:// unless on this machine. The identity providers send agents and requesters
        /// back to it after they sign in; needed with an identity provider. A browser that names
        /// only the address of the page a change starts from (Origin) must name this one.
        #[arg(long, env = "HD_PUBLIC_URL")]
        public_url: Option<String>,
        #[command(flatten)]
        identity_provider: Box<oidc::Settings>,
        #[command(flatten)]
        portal_identity_provider: Box<oidc::PortalSettings>,
    },
    /// Apply pending database migrations and exit; a new database gets the asset kinds and the
    /// topics a help desk starts with.
    Migrate,
    /// Manage customers.
    #[command(subcommand)]
    Customer(cli::CustomerCommand),
    /// Manage agents.
    #[command(subcommand)]
    Agent(cli::AgentCommand),
    /// Manage roles and their permissions.
    #[command(subcommand)]
    Role(cli::RoleCommand),
    /// Manage add-ons.
    #[command(subcommand)]
    Addon(cli::AddonCommand),
    /// How agents and requesters sign in: switch local sign-in and the portal's e-mail link off
    /// and on, and check the identity provider.
    #[command(subcommand)]
    SignIn(cli::SignInCommand),
    /// Import customers, sites, requesters and assets from CSV files: shows what it would do,
    /// and does it with --apply (--help lists the columns).
    Import(cli::ImportArgs),
    /// Print the OpenAPI specification of the HTTP API (needs no database).
    Openapi,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // A missing .env file is fine: the variables can come from the environment.
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("HD_LOG").unwrap_or_else(|_| EnvFilter::new("info,sqlx=warn")),
        )
        // On standard error, so that a command's output holds only what it prints, such as an
        // add-on's token. Colours only on a terminal: container logs stay plain text.
        .with_writer(std::io::stderr)
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stderr()))
        .init();

    // Before parsing, which would refuse the flag in its own words, not naming what replaced it.
    refuse_removed_settings(std::env::args_os())?;
    let cli = Cli::parse();
    // The commands that need no database, so that they work before anything else is set up.
    let command = match cli.command {
        Command::Openapi => {
            println!("{}", http::openapi().to_pretty_json()?);
            return Ok(());
        }
        Command::SignIn(cli::SignInCommand::Check { provider }) => {
            return cli::sign_in_check(*provider, &mut std::io::stdout()).await;
        }
        command => command,
    };
    let (database, tls_warning) = cli.database.connect_options()?;
    // The server warns at every start; a one-off command such as `hd agent add` does not repeat
    // it.
    if let (Some(warning), Command::Serve { .. }) = (&tls_warning, &command) {
        tracing::warn!("{warning}");
    }
    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect_with(database)
        .await
        .context("connecting to the database")?;
    postgres_version::check(&db).await?;
    migrations::apply(&db).await?;

    match command {
        Command::Migrate | Command::Openapi => Ok(()),
        Command::Customer(command) => cli::customer(&db, command).await,
        Command::Agent(command) => cli::agent(&db, command).await,
        Command::Role(command) => cli::role(&db, command).await,
        Command::Addon(command) => cli::addon(&db, command).await,
        Command::SignIn(command) => cli::sign_in(&db, command, &mut std::io::stdout()).await,
        Command::Import(args) => cli::import(&db, args, &mut std::io::stdout()).await,
        Command::Serve {
            listen,
            imap_url,
            smtp_url,
            mail_ca_file,
            mail_from,
            mail_from_name,
            imap_import_existing,
            imap_poll_seconds,
            mail_max_message_bytes,
            web_dir,
            frame_ancestors,
            sign_in_failures,
            sign_in_window_seconds,
            sign_in_links_per_domain,
            trusted_proxies,
            session_idle_minutes,
            session_max_hours,
            public_url,
            identity_provider,
            portal_identity_provider,
        } => {
            let session_limits = auth::SessionLimits::new(session_idle_minutes, session_max_hours)?;
            // A provider configured in part stops the core; one that is down at startup does not,
            // since it is asked only when an agent signs in through it.
            let (identity_provider, identity_provider_activity) = match oidc::Config::from_settings(
                *identity_provider,
                public_url.as_deref(),
            )? {
                Some(config) => {
                    tracing::info!(issuer = %config.issuer.as_str(), "agents can sign in through the OpenID Connect identity provider");
                    let (provider, activity) = http::connect_identity_provider(config)?;
                    (Some(provider), Some(activity))
                }
                None => (None, None),
            };
            // The same for the identity provider for requesters, which only the portal uses.
            let portal_identity_provider = match oidc::Config::from_portal_settings(
                *portal_identity_provider,
                public_url.as_deref(),
            )? {
                Some(config) => {
                    tracing::info!(issuer = %config.issuer.as_str(), "requesters can sign in to the portal through the OpenID Connect identity provider for requesters");
                    Some(oidc::Provider::new(config)?)
                }
                None => None,
            };
            local_sign_in::at_startup(&db, identity_provider.is_some())
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            email_link::at_startup(&db, portal_identity_provider.is_some())
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if let Some(dir) = &web_dir
                && !dir.join("index.html").is_file()
            {
                anyhow::bail!(
                    "HD_WEB_DIR is {}, which has no index.html: point it at the built UI (web/dist)",
                    dir.display()
                );
            }
            let sender = mail_from
                .map(|address| outbound::Sender::new(&address, &mail_from_name))
                .transpose()?;
            if sender.is_none() {
                tracing::warn!("HD_MAIL_FROM is not set: agents cannot reply");
            }
            let smtp_url = smtp_url.read()?;
            let portal_links =
                portal_links(public_url.as_deref(), sender.as_ref(), smtp_url.is_some());
            let mut mail = mail_status::MailStatus::default();
            match imap_url.read()? {
                Some(url) => {
                    let mut config = imap::MailboxConfig::from_url(&url, mail_ca_file.clone())?;
                    config.import_existing = imap_import_existing;
                    config.max_message_bytes = mail_max_message_bytes;
                    tracing::info!(host = %config.host, tls = config.tls, mailbox = %config.mailbox, "reading mail");
                    let tracker = mail_status::Tracker::new(
                        format!("{}:{} ({})", config.host, config.port, config.mailbox),
                        vec![config.password.clone()],
                    );
                    mail.reading = Some(tracker.clone());
                    tokio::spawn(imap::poll(
                        db.clone(),
                        config,
                        Duration::from_secs(imap_poll_seconds.max(1)),
                        tracker,
                        clock::Clock::system(),
                    ));
                }
                None => tracing::warn!("HD_IMAP_URL is not set: no mail will be read"),
            }
            match smtp_url {
                Some(url) => {
                    let transport = outbound::transport(&url, mail_ca_file.as_ref())?;
                    let tracker = outbound::tracker(&url)?;
                    mail.sending = Some(tracker.clone());
                    tokio::spawn(outbound::deliver(
                        db.clone(),
                        transport,
                        Duration::from_secs(5),
                        tracker,
                        clock::Clock::system(),
                    ));
                }
                None => tracing::warn!("HD_SMTP_URL is not set: replies stay in the outbox"),
            }
            let addon_client = addons::http_client()?;
            tokio::spawn(addons::deliver(
                db.clone(),
                addon_client.clone(),
                Duration::from_secs(5),
            ));
            tokio::spawn(auth::forget_ended_every(
                db.clone(),
                session_limits.clone(),
                Duration::from_secs(60),
            ));
            if trusted_proxies.is_empty() {
                tracing::info!("HD_TRUSTED_PROXIES is not set: X-Forwarded-For is ignored");
            }
            let state = http::AppState {
                db,
                sender,
                mail,
                sign_in_limits: sign_in_limits::SignInLimits::new(
                    sign_in_failures,
                    Duration::from_secs(sign_in_window_seconds),
                    sign_in_links_per_domain,
                ),
                session_limits,
                trusted_proxies,
                own_origin: http::OwnOrigin::of(public_url.as_deref()),
                identity_provider,
                identity_provider_activity,
                portal_identity_provider,
                addon_client,
                clock: clock::Clock::system(),
                asset_states: asset_states::Cache::default(),
                portal_links,
                after_answer: tokio_util::task::TaskTracker::new(),
            };
            http::serve(state, listen, web_dir, frame_ancestors).await
        }
    }
}

/// Where requesters' sign-in links to the portal lead and who sends them: under `public_url`
/// (HD_PUBLIC_URL), from `sender` (HD_MAIL_FROM), through the mail server when `smtp` says one is
/// set (HD_SMTP_URL). Without any of them, or with a public address that is not https:// away from
/// this machine, over which a link would travel in clear, the portal sends no links, as the log
/// says; the rest of the help desk works as before.
fn portal_links(
    public_url: Option<&str>,
    sender: Option<&outbound::Sender>,
    smtp: bool,
) -> Option<portal::LinkSender> {
    let why_not = match (
        public_url.map(str::trim).filter(|url| !url.is_empty()),
        sender,
    ) {
        (None, _) => "HD_PUBLIC_URL is not set".to_owned(),
        (_, None) => "HD_MAIL_FROM is not set".to_owned(),
        _ if !smtp => "HD_SMTP_URL is not set".to_owned(),
        (Some(url), Some(sender)) => match oidc::secure_unless_local(url, "HD_PUBLIC_URL") {
            Ok(()) => return Some(portal::LinkSender::new(url, sender.clone())),
            Err(error) => format!("{error:#}"),
        },
    };
    tracing::warn!("{why_not}: requesters cannot get links to sign in to the portal");
    None
}

/// Refuses a setting that is gone, rather than giving the deployment another session length than
/// it asked for: sessions last the same however the agent signs in (ADR 0013). It was the
/// variable HD_OIDC_SESSION_HOURS or the flag --oidc-session-hours of `args`; the variable set to
/// nothing, as a Compose file passes along a variable .env does not set, is no setting.
fn refuse_removed_settings(
    args: impl IntoIterator<Item = std::ffi::OsString>,
) -> anyhow::Result<()> {
    const FLAG: &str = "--oidc-session-hours";
    let flag = args.into_iter().any(|arg| {
        arg.to_str()
            .is_some_and(|arg| arg == FLAG || arg.starts_with(&format!("{FLAG}=")))
    });
    let variable =
        std::env::var("HD_OIDC_SESSION_HOURS").is_ok_and(|value| !value.trim().is_empty());
    let removed = if flag {
        FLAG
    } else if variable {
        "HD_OIDC_SESSION_HOURS"
    } else {
        return Ok(());
    };
    anyhow::bail!(
        "{removed} is no longer read, as sessions now last the same however the agent signs in: \
         remove it, and set HD_SESSION_MAX_HOURS or --session-max-hours (1 to 24 hours from the \
         sign-in, 10 by default) and HD_SESSION_IDLE_MINUTES or --session-idle-minutes (5 to 480 \
         minutes without activity, 60 by default) if the defaults do not suit; in the chart, \
         core.session.maxHours and core.session.idleMinutes"
    )
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, FromArgMatches, Parser};

    use super::{Cli, Command};
    use crate::cli::{AddonCommand, AgentCommand, CustomerCommand, RoleCommand};
    use crate::database::Database;

    /// Sign-in links need the help desk's public address, its own address and a mail server to
    /// send them through; they travel in clear only on this machine.
    #[test]
    fn the_portal_sends_links_only_with_both_addresses_a_mail_server_and_https() {
        let sender = crate::testing::sender();
        let links = |url| super::portal_links(url, Some(&sender), true).is_some();
        assert!(links(Some("https://helpdesk.example.com")));
        assert!(links(Some("http://localhost:5173")));
        assert!(!links(Some("http://helpdesk.example.com")));
        assert!(!links(Some("not a url")));
        assert!(!links(Some("  ")));
        assert!(!links(None));
        let public = Some("https://helpdesk.example.com");
        assert!(super::portal_links(public, None, true).is_none());
        assert!(super::portal_links(public, Some(&sender), false).is_none());
    }

    /// The command line `args` give, with the environment of the tests (such as CI's
    /// HD_DATABASE_URL) left out.
    fn parse(args: &[&str]) -> anyhow::Result<Cli> {
        let mut command = Cli::command();
        let ids: Vec<_> = command
            .get_arguments()
            .filter(|arg| arg.get_env().is_some())
            .map(|arg| arg.get_id().clone())
            .collect();
        for id in ids {
            command = command.mut_arg(id, |arg| arg.env(None::<&'static str>));
        }
        let matches = command.try_get_matches_from(args)?;
        Ok(Cli::from_arg_matches(&matches)?)
    }

    /// The database `args` give on the command line, with the environment of the tests left out.
    fn database(args: &[&str]) -> anyhow::Result<Database> {
        parse(args)?.database.read()
    }

    const DATABASE_URL: &str = "postgres://helpdesk:secret@db.example.com/helpdesk";

    #[test]
    fn a_customer_keeps_its_name_beside_a_database_url() {
        let cli = parse(&[
            "hd",
            "--database-url",
            DATABASE_URL,
            "customer",
            "add",
            "Northgate Studio",
        ])
        .unwrap();
        let Command::Customer(CustomerCommand::Add { name, .. }) = cli.command else {
            panic!("not `customer add`");
        };
        assert_eq!(name, "Northgate Studio");
        assert_eq!(
            cli.database.read().unwrap(),
            Database::Url(DATABASE_URL.to_owned())
        );
    }

    #[test]
    fn an_agent_keeps_its_name_beside_a_database_url() {
        let cli = parse(&[
            "hd",
            "--database-url",
            DATABASE_URL,
            "agent",
            "add",
            "ada@example.com",
            "--name",
            "Ada Agent",
        ])
        .unwrap();
        let Command::Agent(AgentCommand::Add { email, name, .. }) = cli.command else {
            panic!("not `agent add`");
        };
        assert_eq!(
            (email.as_str(), name.as_str()),
            ("ada@example.com", "Ada Agent")
        );
        assert_eq!(
            cli.database.read().unwrap(),
            Database::Url(DATABASE_URL.to_owned())
        );
    }

    #[test]
    fn a_role_keeps_its_name_beside_a_database_url() {
        let cli = parse(&[
            "hd",
            "role",
            "rename",
            "Front Desk",
            "First Line",
            "--database-url",
            DATABASE_URL,
        ])
        .unwrap();
        let Command::Role(RoleCommand::Rename { name, new_name }) = cli.command else {
            panic!("not `role rename`");
        };
        assert_eq!(
            (name.as_str(), new_name.as_str()),
            ("Front Desk", "First Line")
        );
        assert_eq!(
            cli.database.read().unwrap(),
            Database::Url(DATABASE_URL.to_owned())
        );
    }

    #[test]
    fn an_addon_keeps_its_name_beside_a_database_url() {
        let cli = parse(&[
            "hd",
            "--database-url",
            DATABASE_URL,
            "addon",
            "enable",
            "probe-monitor",
        ])
        .unwrap();
        let Command::Addon(AddonCommand::Enable { name }) = cli.command else {
            panic!("not `addon enable`");
        };
        assert_eq!(name, "probe-monitor");
        assert_eq!(
            cli.database.read().unwrap(),
            Database::Url(DATABASE_URL.to_owned())
        );
    }

    #[test]
    fn an_addon_s_new_url_and_new_token_take_its_name() {
        let cli = parse(&[
            "hd",
            "addon",
            "set-url",
            "probe-monitor",
            "http://192.0.2.10:8091",
            "--database-url",
            DATABASE_URL,
        ])
        .unwrap();
        let Command::Addon(AddonCommand::SetUrl { name, url }) = cli.command else {
            panic!("not `addon set-url`");
        };
        assert_eq!(
            (name.as_str(), url.as_str()),
            ("probe-monitor", "http://192.0.2.10:8091")
        );
        let cli = parse(&["hd", "addon", "new-token", "probe-monitor"]).unwrap();
        let Command::Addon(AddonCommand::NewToken { name }) = cli.command else {
            panic!("not `addon new-token`");
        };
        assert_eq!(name, "probe-monitor");
    }

    /// Checks that the help of `command` and of every command under it lists each of `options`.
    fn help_lists(command: &mut clap::Command, path: &str, options: &[String]) {
        let help = command.render_help().to_string();
        for option in options {
            assert!(
                help.contains(option),
                "`{path} --help` lacks {option}:\n{help}"
            );
        }
        // Clap's own `help` command prints the others' help and takes no options.
        for subcommand in command
            .get_subcommands_mut()
            .filter(|subcommand| subcommand.get_name() != "help")
        {
            let path = format!("{path} {}", subcommand.get_name());
            help_lists(subcommand, &path, options);
        }
    }

    #[test]
    fn every_command_lists_the_database_options_in_its_help() {
        let mut command = Cli::command();
        command.build();
        let options: Vec<String> = command
            .get_arguments()
            .filter(|arg| arg.is_global_set())
            .filter_map(|arg| arg.get_long())
            // Each takes a value: `--database-url <` is not found in `--database-url-file <`.
            .map(|long| format!("--{long} <"))
            .collect();
        assert!(
            options.iter().any(|o| o == "--database-name <"),
            "{options:?}"
        );
        help_lists(&mut command, "hd", &options);
    }

    #[test]
    fn the_separate_database_parameters_are_options_of_every_command() {
        assert_eq!(
            database(&[
                "hd",
                "role",
                "list",
                "--database-host",
                "db.example.com",
                "--database-port",
                "6543",
                "--database-name",
                "helpdesk",
                "--database-user",
                "helpdesk_core",
                "--database-password",
                "p@ss/w:rd",
            ])
            .unwrap(),
            Database::Parameters {
                host: "db.example.com".to_owned(),
                port: 6543,
                name: "helpdesk".to_owned(),
                user: "helpdesk_core".to_owned(),
                password: "p@ss/w:rd".to_owned(),
            }
        );
    }

    #[test]
    fn a_database_url_option_with_a_separate_parameter_is_refused_naming_both() {
        let error = database(&[
            "hd",
            "--database-url",
            "postgres://helpdesk:secret@db.example.com/helpdesk",
            "migrate",
            "--database-port",
            "5432",
        ])
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("HD_DATABASE_URL") && error.contains("HD_DATABASE_PORT"),
            "{error}"
        );
    }

    #[test]
    fn database_options_given_in_part_are_refused_naming_what_is_missing() {
        let error = database(&[
            "hd",
            "--database-host",
            "db.example.com",
            "migrate",
            "--database-user",
            "helpdesk_core",
        ])
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("HD_DATABASE_NAME") && error.contains("HD_DATABASE_PASSWORD"),
            "{error}"
        );
        for given in ["HD_DATABASE_HOST", "HD_DATABASE_USER", "HD_DATABASE_PORT"] {
            assert!(!error.contains(given), "{given}: {error}");
        }
    }

    #[test]
    fn the_database_password_option_and_its_file_together_are_refused() {
        let error = database(&[
            "hd",
            "migrate",
            "--database-host",
            "db.example.com",
            "--database-name",
            "helpdesk",
            "--database-user",
            "helpdesk_core",
            "--database-password",
            "p@ss/w:rd",
            "--database-password-file",
            "database-password",
        ])
        .unwrap_err()
        .to_string();
        assert!(
            error.contains("HD_DATABASE_PASSWORD ") && error.contains("HD_DATABASE_PASSWORD_FILE"),
            "{error}"
        );
    }

    /// The secrets of every command, by variable, each checked to have its `_FILE` variant.
    fn secrets(command: &clap::Command, path: &str, found: &mut Vec<String>) {
        let variables: Vec<String> = command
            .get_arguments()
            .filter_map(|arg| arg.get_env())
            .map(|env| env.to_string_lossy().into_owned())
            .collect();
        for arg in command.get_arguments() {
            let Some(env) = arg.get_env().filter(|_| arg.is_hide_env_values_set()) else {
                continue;
            };
            let variable = env.to_string_lossy().into_owned();
            assert!(
                variables.contains(&format!("{variable}_FILE")),
                "`{path}` reads the secret {variable} but not {variable}_FILE"
            );
            found.push(variable);
        }
        for subcommand in command.get_subcommands() {
            secrets(
                subcommand,
                &format!("{path} {}", subcommand.get_name()),
                found,
            );
        }
    }

    /// Clap's own checks of the command line, such as every argument of a command having a name
    /// of its own, which it makes only once a command is used.
    #[test]
    fn the_command_line_is_well_formed() {
        Cli::command().debug_assert();
    }

    /// `hd serve` with `value` as the largest message read whole: what it is taken for, or how
    /// it is refused.
    fn max_message_bytes(value: Option<&str>) -> Result<u64, String> {
        let given = value.map(|v| format!("--mail-max-message-bytes={v}"));
        let command = ["hd", "serve"].into_iter().map(str::to_owned).chain(given);
        match Cli::try_parse_from(command)
            .map_err(|e| e.to_string())?
            .command
        {
            Command::Serve {
                mail_max_message_bytes,
                ..
            } => Ok(mail_max_message_bytes),
            _ => unreachable!("not `hd serve`"),
        }
    }

    /// The limit is 25 MiB by default; a value that is no positive number, empty as Compose
    /// passes a line without a value, or more than the core reads, stops the start with a sentence
    /// naming the variable.
    #[test]
    fn a_message_limit_that_is_not_a_positive_number_stops_the_core() {
        assert_eq!(max_message_bytes(None), Ok(26_214_400));
        assert_eq!(max_message_bytes(Some("1")), Ok(1));
        assert_eq!(max_message_bytes(Some("268435456")), Ok(268_435_456));
        for refused in ["0", "-1", "25MB", "2.5", "", "268435457"] {
            let error = max_message_bytes(Some(refused)).unwrap_err();
            assert!(
                error.contains(
                    "HD_MAIL_MAX_MESSAGE_BYTES must be a positive number of bytes, at most \
                     268435456, such as 26214400"
                ),
                "{refused:?}: {error}"
            );
        }
    }

    /// `hd serve` with `value` as the sites that may show the help desk in a frame: accepted, or
    /// how it is refused.
    fn frame_ancestors(value: &str) -> Result<(), String> {
        let given = format!("--frame-ancestors={value}");
        Cli::try_parse_from(["hd", "serve", &given])
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// No site, as Compose passes a line without a value, or a list of origins; anything else
    /// stops the start with a sentence naming the variable and the entry.
    #[test]
    fn sites_to_be_framed_by_that_are_not_origins_stop_the_core() {
        for accepted in [
            "",
            " ",
            "https://intranet.example.com",
            "https://intranet.example.com, http://192.0.2.10:8080,",
        ] {
            assert_eq!(frame_ancestors(accepted), Ok(()), "{accepted:?}");
        }
        for refused in [
            "intranet.example.com",
            "*",
            "https://*.example.com",
            "https:",
            "https://",
            "ftp://intranet.example.com",
            "https://intranet.example.com/",
            "https://intranet.example.com/wiki",
            "https://intranet.example.com?a=b",
            "https://ada@intranet.example.com",
            "https://intranet.example.com:",
            "https://intranet.example.com:0",
            "https://intranet.example.com:+443",
            "https://intranet.example.com:65536",
            "https://intranet..example.com",
            "https://[2001:db8::1]",
            "https://b\u{fc}ro.example.com",
            "'self'",
            "https://intranet.example.com https://wiki.example.com",
            "https://intranet.example.com; script-src *",
            "https://intranet.example.com\r\nX-Test: 1",
        ] {
            let error =
                frame_ancestors(&format!("https://wiki.example.com,{refused}")).unwrap_err();
            assert!(
                error.contains("HD_FRAME_ANCESTORS must be a list of origins separated by commas")
                    && error.contains(&format!("{refused:?} is not one")),
                "{refused:?}: {error}"
            );
        }
    }

    #[test]
    fn every_secret_can_be_read_from_a_file() {
        let mut found = Vec::new();
        secrets(&Cli::command(), "hd", &mut found);
        // A secret missing here is one the walk above no longer sees: its value is not hidden.
        for secret in [
            "HD_DATABASE_URL",
            "HD_DATABASE_PASSWORD",
            "HD_IMAP_URL",
            "HD_SMTP_URL",
            "HD_AGENT_PASSWORD",
            "HD_OIDC_CLIENT_SECRET",
            "HD_PORTAL_OIDC_CLIENT_SECRET",
        ] {
            assert!(
                found.iter().any(|f| f == secret),
                "{secret} is not a secret: {found:?}"
            );
        }
    }
}
