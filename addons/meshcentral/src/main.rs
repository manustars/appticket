use clap::Parser;
use hd_addon_sdk::Client;
use hd_meshcentral::check;
use hd_meshcentral::config::Config;
use hd_meshcentral::meshcentral::MeshCentral;
use hd_meshcentral::sync::Syncer;
use tracing_subscriber::EnvFilter;

/// The MeshCentral add-on: without a command, it sends MeshCentral's device groups to the help
/// desk as the name list of its system, now and at each interval.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Tells whether the add-on gets into MeshCentral, which device groups it sees and who
    /// covers each of their names.
    Check,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let config = Config::from_env()?;
    if let Some(Command::Check) = cli.command {
        print!("{}", check::run(&config).await?);
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_env("HD_MESHCENTRAL_LOG")
                .unwrap_or_else(|_| EnvFilter::new("info")),
        )
        // Colours only on a terminal: container logs stay plain text.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();

    let meshcentral = MeshCentral::new(
        &config.meshcentral_url,
        config.ca_file.as_deref(),
        config.login_token.clone(),
        config.meshcentral_timeout,
    )?;
    let sync = Syncer::new(
        Client::new(&config.core_url, &config.core_token)?,
        meshcentral,
        config.system.clone(),
    );
    tracing::info!(
        url = %config.meshcentral_url,
        system = %config.system,
        interval_seconds = config.interval.as_secs(),
        "reading MeshCentral's device groups now and at each interval"
    );
    let mut ticks = tokio::time::interval(config.interval);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = ticks.tick() => match sync.run().await {
                Ok(round) => tracing::info!(?round, "round done"),
                Err(e) => tracing::error!(
                    error = format!("{e:#}"),
                    "round stopped; the name list and the conflicts stay as they were"
                ),
            },
        }
    }
    Ok(())
}

/// Ctrl-C, or SIGTERM where there is one: a container's stop signal.
async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = terminate.recv() => {}
                }
            }
            Err(_) => {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
