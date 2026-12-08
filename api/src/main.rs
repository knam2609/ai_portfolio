//! portfolio-api: `portfolio-api [--config PATH]` (or set PORTFOLIO_API_CONFIG).
//! Without either it reads config/dev.toml, relative to the working directory.
#![forbid(unsafe_code)]

use std::net::SocketAddr;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use portfolio_api::config::Config;
use portfolio_api::{router, startup};
use tokio::net::TcpListener;
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

const DEFAULT_CONFIG: &str = "config/dev.toml";
const USAGE: &str = "usage: portfolio-api [--config PATH]  (or set PORTFOLIO_API_CONFIG)";
const SWEEP_EVERY: Duration = Duration::from_secs(60);
const PURGE_EVERY: Duration = Duration::from_secs(3600);

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();

    let Some(path) = config_path() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(path).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            error!(error = %e, "portfolio-api refused to start or stopped");
            ExitCode::FAILURE
        }
    }
}

fn config_path() -> Option<PathBuf> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => Some(
            std::env::var_os("PORTFOLIO_API_CONFIG")
                .map_or_else(|| PathBuf::from(DEFAULT_CONFIG), PathBuf::from),
        ),
        [flag, path] if flag == "--config" => Some(PathBuf::from(path)),
        _ => None,
    }
}

async fn run(path: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::load(&path)?;
    let bind = config.server.bind;
    let state = startup(config).await?;

    // Forget expired sessions and quiet rate-limit buckets.
    let sweeper = state.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(SWEEP_EVERY);
        loop {
            tick.tick().await;
            sweeper.sessions.purge_expired();
            sweeper.session_limiter.sweep();
            sweeper.chat_limiter.sweep();
        }
    });
    // Delete audit rows past retention: now, then hourly (AGENTS.md rule 8).
    let audit = state.audit.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(PURGE_EVERY);
        loop {
            tick.tick().await;
            audit.purge(unix_now());
        }
    });

    let audit = state.audit.clone();
    let listener = TcpListener::bind(bind).await?;
    info!(%bind, "listening");
    // Connect info gives the peer address when there is no CF-Connecting-IP (development).
    axum::serve(
        listener,
        router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    audit.flush().await;
    info!("stopped");
    Ok(())
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Ctrl-C, or SIGTERM from launchd.
async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    match signal(SignalKind::terminate()) {
        Ok(mut term) => {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
        }
        Err(_) => {
            let _ = tokio::signal::ctrl_c().await;
        }
    }
}
