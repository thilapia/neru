mod net;

use color_eyre::eyre::WrapErr;
use net::redis::RedisServer;
use std::io::{self, IsTerminal};
use std::num::{NonZeroU64, NonZeroUsize};
use std::process::ExitCode;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

#[tokio::main]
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

async fn run() -> color_eyre::Result<()> {
    color_eyre::install().wrap_err("could not install the panic reporter")?;

    let shards_count = NonZeroUsize::try_from(16_usize).wrap_err("invalid default shard count")?;
    let maximum_memory =
        NonZeroU64::try_from(64_u64 * 1024 * 1024).wrap_err("invalid default memory limit")?;
    let shutdown = CancellationToken::new();

    let server = RedisServer::new(shards_count, maximum_memory);
    let mut server_task = tokio::spawn(server.start("0.0.0.0:6379", shutdown.clone()));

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
