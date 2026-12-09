use super::{commands::execute, reply_writer::ReplyWriter};
use crate::config::ConnectionConfig;
use futures_util::{FutureExt, StreamExt};
use neru_resp2::codec::{CodecError, TokioCommandCodec};
use neru_store::Store;
use std::pin::pin;
use std::sync::Arc;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio_util::codec::FramedRead;
use tokio_util::sync::CancellationToken;

/// Reads validated requests and sends replies in the client's command order.
pub(super) async fn connection_handler(
    mut stream: TcpStream,
    store: Arc<Store>,
    shutdown: CancellationToken,
    config: ConnectionConfig,
) -> Result<(), CodecError> {
    stream.set_nodelay(true)?;
    let (reader, mut output) = stream.split();
    let codec = TokioCommandCodec::new(config.max_frame_bytes);
    let mut input = FramedRead::new(reader, codec);
    let mut replies = ReplyWriter::default();

    let result = 'connection: loop {
        let mut next = tokio::select! {
            biased;
            _ = shutdown.cancelled() => break Ok(()),
            request = input.next() => request,
        };

        loop {
            let request = match next {
                Some(Ok(request)) => request,
                Some(Err(error)) => break 'connection Err(error),
                None => break 'connection Ok(()),
            };
            let mut dispatch = pin!(execute(&store, request));
            let reply = if replies.is_empty() {
                dispatch.await
            } else {
                // A queued shard command can yield. Let earlier replies reach the client while it waits.
                tokio::select! {
                    biased;
                    reply = &mut dispatch => reply,
                    flushed = replies.flush(&mut output) => {
                        flushed?;
                        dispatch.await
                    }
                }
            };
            replies.push(reply);

            if replies.len() >= config.replies_per_batch.get()
                || replies.bytes() >= config.pending_reply_bytes.get()
                || input.read_buffer().is_empty()
                || shutdown.is_cancelled()
            {
                break;
            }

            // If the next frame is fragmented, send completed replies before reading again.
            match input.next().now_or_never() {
                Some(request) => next = request,
                None => break,
            }
        }
        replies.flush(&mut output).await?;
    };

    replies.flush(&mut output).await?;
    output.shutdown().await?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use neru_store::StoreConfig;
    use std::num::{NonZeroU64, NonZeroUsize};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    #[tokio::test]
    async fn pipelines_set_and_expire_options_through_the_store() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = Store::start_configured(neru_store::StoreConfig::default())?;
        let handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));

        client
            .write_all(
                b"*4\r\n$3\r\nSET\r\n$1\r\nk\r\n$3\r\nold\r\n$2\r\nNX\r\n\
                  *5\r\n$3\r\nSET\r\n$1\r\nk\r\n$7\r\nignored\r\n$2\r\nNX\r\n$3\r\nGET\r\n\
                  *4\r\n$7\r\nPEXPIRE\r\n$1\r\nk\r\n$6\r\n120000\r\n$2\r\nNX\r\n\
                  *6\r\n$3\r\nSET\r\n$1\r\nk\r\n$3\r\na\x00\xff\r\n$2\r\nXX\r\n$3\r\nGET\r\n$7\r\nKEEPTTL\r\n\
                  *4\r\n$7\r\nPEXPIRE\r\n$1\r\nk\r\n$1\r\n0\r\n$2\r\nNX\r\n\
                  *2\r\n$3\r\nGET\r\n$1\r\nk\r\n\
                  *4\r\n$7\r\nPEXPIRE\r\n$1\r\nk\r\n$1\r\n0\r\n$2\r\nXX\r\n\
                  *2\r\n$4\r\nPTTL\r\n$1\r\nk\r\n",
            )
            .await?;
        client.shutdown().await?;

        let mut replies = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut replies)).await??;
        assert_eq!(
            replies,
            b"+OK\r\n$3\r\nold\r\n:1\r\n$3\r\nold\r\n:0\r\n$3\r\na\x00\xff\r\n:1\r\n:-2\r\n"
        );
        timeout(Duration::from_secs(3), handler).await???;
        Ok(())
    }

    #[tokio::test]
    async fn echoes_binary_ping_and_keeps_command_errors_in_pipeline_order()
    -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = start_store(1, 1024)?;
        let handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));

        client
            .write_all(
                b"*2\r\n$4\r\nPING\r\n$2\r\n\x00\xff\r\n\
              *1\r\n$3\r\nGET\r\n\
              *4\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n$2\r\nNX\r\n\
              *2\r\n$3\r\nGET\r\n$1\r\nk\r\n",
            )
            .await?;
        client.shutdown().await?;

        let mut replies = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut replies)).await??;
        assert_eq!(
            replies,
            b"$2\r\n\x00\xff\r\n\
              -ERR wrong number or type of arguments for 'get' command\r\n\
              +OK\r\n\
              $1\r\nv\r\n"
        );
        timeout(Duration::from_secs(3), handler).await???;
        Ok(())
    }

    #[tokio::test]
    async fn enables_nodelay_on_the_accepted_socket() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        socket.set_nodelay(false)?;
        let socket = socket.into_std()?;
        let probe = socket.try_clone()?;
        let store = start_store(1, 1)?;
        let handler = tokio::spawn(connection_handler(
            TcpStream::from_std(socket)?,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));

        client.write_all(b"*1\r\n$4\r\nPING\r\n").await?;
        let mut reply = [0; 7];
        timeout(Duration::from_secs(3), client.read_exact(&mut reply)).await??;
        assert_eq!(&reply, b"+PONG\r\n");
        assert!(probe.nodelay()?);
        drop((probe, client));
        timeout(Duration::from_secs(3), handler).await???;
        Ok(())
    }

    #[tokio::test]
    async fn flushes_replies_before_waiting_for_the_rest_of_a_command() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = start_store(1, 1)?;
        let handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));

        client
            .write_all(b"*1\r\n$4\r\nPING\r\n*1\r\n$4\r\nPI")
            .await?;
        let mut reply = [0; 7];
        timeout(Duration::from_secs(3), client.read_exact(&mut reply)).await??;
        assert_eq!(&reply, b"+PONG\r\n");

        let mut remaining = b"NG\r\n".to_vec();
        remaining.extend(b"*1\r\n$4\r\nPING\r\n".repeat(128));
        client.write_all(&remaining).await?;
        client.shutdown().await?;

        let mut replies = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut replies)).await??;
        assert_eq!(replies, b"+PONG\r\n".repeat(129));
        timeout(Duration::from_secs(3), handler).await???;
        Ok(())
    }

    #[tokio::test]
    async fn flushes_a_large_reply_and_preserves_completed_replies_on_frame_error()
    -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = start_store(1, 1024 * 1024)?;
        let value = Bytes::from(b"\x00\xffa\r\n".repeat(64 * 1024));
        store.set(Bytes::from_static(b"k"), value.clone()).await?;
        let config = ConnectionConfig {
            max_frame_bytes: NonZeroUsize::new(64).unwrap(),
            pending_reply_bytes: NonZeroUsize::new(32).unwrap(),
            ..ConnectionConfig::default()
        };
        let handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            config,
        ));

        let mut commands =
            b"*2\r\n$3\r\nGET\r\n$1\r\nk\r\n*1\r\n$4\r\nPING\r\n*2\r\n$4\r\nPING\r\n$80\r\n"
                .to_vec();
        commands.extend_from_slice(&[b'x'; 80]);
        commands.extend_from_slice(b"\r\n");
        client.write_all(&commands).await?;

        let mut expected = format!("${}\r\n", value.len()).into_bytes();
        expected.extend_from_slice(&value);
        expected.extend_from_slice(b"\r\n+PONG\r\n");
        let mut replies = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut replies)).await??;
        assert_eq!(replies, expected);
        assert!(matches!(
            timeout(Duration::from_secs(3), handler).await??,
            Err(CodecError::FrameTooLarge)
        ));
        Ok(())
    }

    #[tokio::test]
    async fn del_counts_only_live_keys_and_validates_before_mutating() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = start_store(4, 32)?;
        store
            .set(Bytes::from_static(b"\x00\xff"), Bytes::from_static(&[1]))
            .await?;
        store.set(Bytes::new(), Bytes::from_static(&[2])).await?;
        store
            .set_from_frame(
                Bytes::from_static(b"expired3"),
                0..7,
                7..8,
                neru_store::SetOptions {
                    expiry: neru_store::SetExpiry::UnixTime(Duration::from_millis(1)),
                    ..Default::default()
                },
            )
            .await?;
        store
            .set(Bytes::from_static(b"solo"), Bytes::from_static(&[4]))
            .await?;
        let handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));

        client
            .write_all(
                b"*1\r\n$3\r\nDEL\r\n\
                  *3\r\n$3\r\nDEL\r\n$2\r\n\x00\xff\r\n:1\r\n\
                  *6\r\n$3\r\ndEl\r\n$2\r\n\x00\xff\r\n$0\r\n\r\n$2\r\n\x00\xff\r\n$7\r\nexpired\r\n$7\r\nmissing\r\n\
                  *2\r\n$3\r\nDEL\r\n$4\r\nsolo\r\n\
                  *2\r\n$3\r\nDEL\r\n$0\r\n\r\n\
                  *2\r\n$3\r\nGET\r\n$2\r\n\x00\xff\r\n",
            )
            .await?;
        client.shutdown().await?;

        let mut replies = Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut replies)).await??;
        assert_eq!(
            replies,
            b"-ERR wrong number or type of arguments for 'del' command\r\n\
              -ERR wrong number or type of arguments for 'del' command\r\n\
              :2\r\n:1\r\n:0\r\n$-1\r\n",
        );

        timeout(Duration::from_secs(3), handler).await???;
        Ok(())
    }

    #[tokio::test]
    async fn pipelined_commands_run_in_order_and_share_the_store() -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let store = start_store(1, 1024)?;

        let mut writer = TcpStream::connect(addr).await?;
        let (socket, _) = listener.accept().await?;
        let writer_handler = tokio::spawn(connection_handler(
            socket,
            Arc::clone(&store),
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));
        writer
            .write_all(b"*3\r\n$3\r\nsEt\r\n$2\r\n\x00\xff\r\n$3\r\n")
            .await?;
        writer
            .write_all(b"a\x00\xff\r\n*2\r\n$3\r\nGET\r\n$2\r\n\x00\xff\r\n")
            .await?;

        let mut replies = [0; b"+OK\r\n$3\r\na\x00\xff\r\n".len()];
        timeout(Duration::from_secs(3), writer.read_exact(&mut replies)).await??;
        assert_eq!(&replies, b"+OK\r\n$3\r\na\x00\xff\r\n");

        let mut reader = TcpStream::connect(addr).await?;
        let (socket, _) = listener.accept().await?;
        let reader_handler = tokio::spawn(connection_handler(
            socket,
            store,
            CancellationToken::new(),
            ConnectionConfig::default(),
        ));
        reader
            .write_all(b"*2\r\n$3\r\nGET\r\n$2\r\n\x00\xff\r\n")
            .await?;
        let mut reply = [0; b"$3\r\na\x00\xff\r\n".len()];

        timeout(Duration::from_secs(3), reader.read_exact(&mut reply)).await??;
        assert_eq!(&reply, b"$3\r\na\x00\xff\r\n");

        drop((writer, reader));

        timeout(Duration::from_secs(3), writer_handler).await???;
        timeout(Duration::from_secs(3), reader_handler).await???;

        Ok(())
    }

    fn start_store(shards: usize, bytes: u64) -> std::io::Result<Arc<Store>> {
        Store::start_configured(StoreConfig {
            shard_count: NonZeroUsize::new(shards).unwrap(),
            byte_limit_per_shard: NonZeroU64::new(bytes).unwrap(),
            ..StoreConfig::default()
        })
    }
}
