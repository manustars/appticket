use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use futures_util::FutureExt;
use hd_addon_sdk::{Client, Verifier};
use hd_meshcentral::config::Config;
use hd_meshcentral::details::{self, Cache};
use hd_meshcentral::meshcentral::MeshCentral;
use hd_meshcentral::sync::Syncer;
use hd_meshcentral::{check, schedule, watch};
use tracing_subscriber::EnvFilter;

/// The MeshCentral add-on: without a command, it sends MeshCentral's device groups to the help
/// desk as the name list of its system, and the devices of the groups customers cover as their
/// assets, now and at each interval, and answers the core's reads of their live details.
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

    // The devices' live state, kept by a session of its own and answered from memory.
    let meshcentral = MeshCentral::from_config(&config)?;
    let cache = Arc::new(Cache::new(&config.public_url));
    let sync = Syncer::new(
        Client::new(&config.core_url, &config.core_token)?,
        // A copy: a refused login holds back the rounds and the persistent session together.
        meshcentral.clone(),
        config.system.clone(),
        config.kinds.clone(),
    )
    .with_ignored_serials(config.ignored_serials.clone())
    .with_details(cache.clone());
    let listener = tokio::net::TcpListener::bind(config.listen)
        .await
        .with_context(|| format!("listening on {}", config.listen))?;
    tracing::info!(
        url = %config.meshcentral_url,
        system = %config.system,
        interval_seconds = config.interval.as_secs(),
        listen = %config.listen,
        "reading MeshCentral's device groups and their devices now and at each interval, and \
         answering the core's reads of their live details"
    );
    // Listening from now on: a signal during a round ends the add-on once the round is done.
    let shutdown = tokio::spawn(shutdown_signal()).map(|_| ()).boxed().shared();
    let app = details::router(cache.clone(), Verifier::new(config.event_secret.clone()));
    // The server stops when told to, after the rounds: ending before then is a failure.
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(
        axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .into_future(),
    );
    // It takes the cache down whenever it stops, a panic included, and stops only at shutdown.
    let mut watcher = tokio::spawn(watch::run_until(meshcentral, cache, shutdown.clone()));
    let rounds = schedule::run_until(config.interval, || sync.run(), shutdown.clone());
    tokio::pin!(rounds);
    let mut watching = true;
    tokio::select! {
        _ = &mut rounds => {}
        served = &mut server => {
            served
                .context("the server of live details failed")?
                .context("answering the core's reads of live details")?;
            anyhow::bail!("stopped answering the core's reads of live details");
        }
        kept = &mut watcher => {
            kept.context("keeping the devices' live state failed")?;
            watching = false;
            // At shutdown: the round in progress finishes.
            (&mut rounds).await;
        }
    }
    let _ = stop.send(());
    if watching {
        watcher
            .await
            .context("keeping the devices' live state failed")?;
    }
    server
        .await
        .context("the server of live details failed")?
        .context("answering the core's reads of live details")?;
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
