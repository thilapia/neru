mod config;
mod net;

use color_eyre::eyre::WrapErr;
use config::ServerConfig;
use net::redis::RedisServer;
use std::io::{self, IsTerminal};
use std::process::ExitCode;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    if let Err(error) = tracing_subscriber::fmt()
        .compact()
        .with_env_filter(EnvFilter::from_default_env())
        .with_writer(io::stderr)
        .with_ansi(io::stderr().is_terminal())
        .try_init()
    {
        eprintln!("Failed to initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %format_args!("{error:#}"), "Neru stopped");
            ExitCode::FAILURE
        }
    }
}

/// Starts the server and coordinates shutdown on Ctrl+C.
async fn run() -> color_eyre::Result<()> {
    color_eyre::install().wrap_err("could not install the panic reporter")?;

    let config = ServerConfig::load()?;
    let shutdown = CancellationToken::new();

    let mut server_task = tokio::spawn(RedisServer::start(config, shutdown.clone()));

    tokio::select! {
        signal = tokio::signal::ctrl_c() => {
            shutdown.cancel();
            server_task.await.wrap_err("Redis server task failed")??;
            signal.wrap_err("could not listen for Ctrl+C")?;
        }
        result = &mut server_task => {
            shutdown.cancel();
            result.wrap_err("Redis server task failed")??;
        }
    }

    Ok(())
}
