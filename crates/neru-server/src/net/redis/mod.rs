mod commands;
mod connection_handler;
mod connection_workers;
mod reply;
mod reply_writer;

use crate::config::{ConnectionConfig, ServerConfig};
use crate::net::redis::connection_handler::connection_handler;
use color_eyre::eyre::WrapErr;
use neru_store::Store;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::task::JoinSet;
use tokio::time::{Instant, timeout_at};
use tokio_util::sync::CancellationToken;

/// Runs the TCP listener and shares the shard router across active clients.
pub(crate) struct RedisServer {
    /// Shared handle to the storage engine.
    store: Arc<Store>,

    workers: connection_workers::ConnectionWorkers,

    /// Transport settings applied to each accepted socket.
    connection: ConnectionConfig,

    /// Time available to finish replies after the listener stops.
    shutdown_grace: Duration,
}

impl RedisServer {
    /// Starts worker threads with the configured shard limits.
    fn new(config: ServerConfig) -> std::io::Result<Self> {
        Ok(Self {
            store: Store::start_configured(config.store)?,
            workers: connection_workers::ConnectionWorkers::start()?,
            connection: config.connection,
            shutdown_grace: config.shutdown_grace,
        })
    }

    /// Binds the listener and serves connections until shutdown or a listener error.
    pub(crate) async fn start(
        config: ServerConfig,
        shutdown: CancellationToken,
    ) -> color_eyre::Result<()> {
        let _cancel_on_exit = shutdown.clone().drop_guard();
        let listener = TcpListener::bind(&config.listen_addr)
            .await
            .wrap_err_with(|| {
                format!(
                    "could not bind the Redis listener to {}",
                    config.listen_addr
                )
            })?;
        let address = listener.local_addr()?;
        let store_config = config.store;
        let server = tokio::task::spawn_blocking(move || Self::new(config))
            .await
            .wrap_err("store startup task failed")?
            .wrap_err("could not start the server workers")?;
        tracing::info!(
            %address,
            store = ?store_config,
            max_frame_bytes = server.connection.max_frame_bytes.get(),
            replies_per_batch = server.connection.replies_per_batch.get(),
            pending_reply_bytes = server.connection.pending_reply_bytes.get(),
            shutdown_grace = ?server.shutdown_grace,
            "Redis listener started"
        );

        server.serve(listener, shutdown).await
    }

    /// Accepts clients and drains their tasks within the shutdown grace period.
    async fn serve(
        mut self,
        listener: TcpListener,
        shutdown: CancellationToken,
    ) -> color_eyre::Result<()> {
        let mut connections = JoinSet::new();
        let mut result = loop {
            let (socket, peer, runtime) = tokio::select! {
                biased;
                _ = shutdown.cancelled() => break Ok(()),
                Some(result) = connections.join_next(), if !connections.is_empty() => {
                    if let Err(error) = result {
                        break Err(error.into());
                    }
                    continue;
                }
                accepted = self.workers.accept(&listener) => match accepted {
                    Ok(connection) => connection,
                    Err(error) => break Err(error.into()),
                }
            };
            let store = Arc::clone(&self.store);
            let shutdown = shutdown.child_token();
            let config = self.connection;
            connections.spawn_on(
                async move {
                    if let Err(error) = connection_handler(socket, store, shutdown, config).await {
                        tracing::debug!(%peer, %error, "Redis connection closed with an error");
                    }
                },
                runtime,
            );
        };

        drop(listener);
        shutdown.cancel();
        let deadline = Instant::now() + self.shutdown_grace;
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
        tokio::task::spawn_blocking(move || drop(self)).await?;
        result
    }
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
        let server = RedisServer::new(ServerConfig::default())?;
        let server_task = tokio::spawn(server.serve(listener, shutdown.clone()));

        let mut clients = [
            TcpStream::connect(address).await?,
            TcpStream::connect(address).await?,
        ];
        let mut reply = [0; 7];
        for client in &mut clients {
            client.write_all(b"*1\r\n$4\r\nPING\r\n").await?;
            timeout(Duration::from_secs(3), client.read_exact(&mut reply)).await??;
            assert_eq!(&reply, b"+PONG\r\n");
        }

        // Connections can run on distinct reactors and must see acknowledged writes.
        clients[0]
            .write_all(b"*3\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n")
            .await?;
        let mut ack = [0; 5];
        timeout(Duration::from_secs(3), clients[0].read_exact(&mut ack)).await??;
        assert_eq!(&ack, b"+OK\r\n");
        clients[1]
            .write_all(b"*2\r\n$3\r\nGET\r\n$1\r\nk\r\n")
            .await?;
        timeout(Duration::from_secs(3), clients[1].read_exact(&mut reply)).await??;
        assert_eq!(&reply, b"$1\r\nv\r\n");

        shutdown.cancel();
        timeout(Duration::from_secs(3), server_task).await???;
        for client in &mut clients {
            assert_eq!(
                timeout(Duration::from_secs(3), client.read(&mut reply)).await??,
                0
            );
        }
        assert!(TcpStream::connect(address).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn startup_failure_cancels_the_global_token() {
        let shutdown = CancellationToken::new();
        let config = ServerConfig {
            listen_addr: String::new(),
            ..ServerConfig::default()
        };
        assert!(RedisServer::start(config, shutdown.clone()).await.is_err());
        assert!(shutdown.is_cancelled());
    }
}
