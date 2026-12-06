mod commands;
mod connection_handler;

use crate::net::redis::connection_handler::connection_handler;
use color_eyre::eyre::WrapErr;
use neru_store::Store;
use std::num::{NonZeroU64, NonZeroUsize};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

pub struct RedisServer {
    store: Arc<Store>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;
    use tokio::time::timeout;
    use tokio_util::sync::CancellationToken;

    #[tokio::test]
    async fn shutdown_closes_the_listener_and_idle_connections() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let shutdown = CancellationToken::new();
        let server = RedisServer::new(NonZeroUsize::MIN, NonZeroU64::MIN);
        let server_task = tokio::spawn(server.serve(listener, shutdown.clone()));

        let mut client = TcpStream::connect(address).await?;
        client.write_all(b"*1\r\n$4\r\nPING\r\n").await?;
        let mut reply = [0; 7];
        timeout(Duration::from_secs(3), client.read_exact(&mut reply)).await??;
        assert_eq!(&reply, b"+PONG\r\n");

        shutdown.cancel();
        timeout(Duration::from_secs(3), server_task).await???;
        assert_eq!(
            timeout(Duration::from_secs(3), client.read(&mut reply)).await??,
            0
        );
        assert!(TcpStream::connect(address).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn startup_failure_cancels_the_global_token() {
        let shutdown = CancellationToken::new();
        let server = RedisServer::new(NonZeroUsize::MIN, NonZeroU64::MIN);

        assert!(server.start("", shutdown.clone()).await.is_err());
        assert!(shutdown.is_cancelled());
    }
}

impl RedisServer {
    pub fn new(shards_count: NonZeroUsize, maximum_memory: NonZeroU64) -> Self {
        Self {
            store: Store::new(shards_count, maximum_memory),
        }
    }

    pub async fn start(self, address: &str, shutdown: CancellationToken) -> color_eyre::Result<()> {
        let _cancel_on_exit = shutdown.clone().drop_guard();
        let listener = TcpListener::bind(address)
            .await
            .wrap_err_with(|| format!("could not bind the Redis listener to {address}"))?;
        self.serve(listener, shutdown).await
    }

    async fn serve(
        self,
        listener: TcpListener,
        shutdown: CancellationToken,
    ) -> color_eyre::Result<()> {
        let mut connections = JoinSet::new();
        let mut result = loop {
            let (socket, peer) = tokio::select! {
                biased;
                _ = shutdown.cancelled() => break Ok(()),
                Some(result) = connections.join_next(), if !connections.is_empty() => {
                    if let Err(error) = result {
                        break Err(error.into());
                    }
                    continue;
                }
                accepted = listener.accept() => match accepted {
                    Ok(connection) => connection,
                    Err(error) => break Err(error.into()),
                }
            };
            let store = Arc::clone(&self.store);
            let shutdown = shutdown.clone();
            connections.spawn(async move {
                if let Err(error) = connection_handler(socket, store, shutdown).await {
                    tracing::debug!(%peer, %error, "Redis connection closed with an error");
                }
            });
        };

        drop(listener);
        shutdown.cancel();
        let deadline = Instant::now() + SHUTDOWN_GRACE;
        loop {
            match timeout_at(deadline, connections.join_next()).await {
                Ok(Some(Ok(()))) => {}
                Ok(Some(Err(error))) => {
                    if result.is_ok() {
                        result = Err(error.into());
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    tracing::warn!(
                        remaining = connections.len(),
                        "Redis shutdown grace period expired"
                    );
                    connections.shutdown().await;
                    break;
                }
            }
        }
        result
    }
}
