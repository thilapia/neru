use super::commands::execute;
use futures_util::{FutureExt, SinkExt};
use neru_resp2::{
    Frame,
    codec::{CodecError, TokioCodec},
};
use neru_store::Store;
use std::num::NonZeroUsize;
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_stream::StreamExt;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

const MAX_REPLIES_PER_BATCH: usize = 64;
const MAX_FRAME_LEN: NonZeroUsize = NonZeroUsize::new(512 * 1024 * 1024).unwrap();

pub(super) async fn connection_handler(
    stream: TcpStream,
    store: Arc<Store>,
    shutdown: CancellationToken,
) -> Result<(), CodecError> {
    stream.set_nodelay(true)?;

    let mut connection = Framed::new(stream, TokioCodec::new(MAX_FRAME_LEN));

    'connection: loop {
        let frame = tokio::select! {
            biased;
            _ = shutdown.cancelled() => break,
            frame = connection.try_next() => frame?,
        };

        let Some(frame) = frame else {
            break;
        };

        let decoder = connection.codec().decoder();
        let reply = execute(&store, decoder, frame.frame(decoder));
        connection.feed(reply.frame()).await?;

        // Drain buffered requests in order. A partial frame must not delay pending replies.
        for _ in 1..MAX_REPLIES_PER_BATCH {
            if connection.read_buffer().is_empty() {
                break;
            }
            if shutdown.is_cancelled() {
                break 'connection;
            }
            match connection.try_next().now_or_never() {
                Some(Ok(Some(frame))) => {
                    let decoder = connection.codec().decoder();
                    let reply = execute(&store, decoder, frame.frame(decoder));
                    connection.feed(reply.frame()).await?;
                }
                Some(Ok(None)) => break 'connection,
                Some(Err(error)) => {
                    SinkExt::<Frame<'_>>::flush(&mut connection).await?;
                    return Err(error);
                }
                None => break,
            }
        }
        SinkExt::<Frame<'_>>::flush(&mut connection).await?;
    }

    SinkExt::<Frame<'_>>::close(&mut connection).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::{NonZeroU64, NonZeroUsize};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::time::timeout;

    #[tokio::test]
    async fn echoes_binary_ping_and_keeps_command_errors_in_pipeline_order()
    -> color_eyre::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        let handler = tokio::spawn(connection_handler(socket, store, CancellationToken::new()));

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
              -ERR syntax error\r\n\
              $-1\r\n"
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
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::MIN);
        let handler = tokio::spawn(connection_handler(
            TcpStream::from_std(socket)?,
            store,
            CancellationToken::new(),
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
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::MIN);
        let handler = tokio::spawn(connection_handler(socket, store, CancellationToken::new()));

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
    async fn del_counts_only_live_keys_and_validates_before_mutating() -> color_eyre::Result<()> {
        use neru_store::Entry;

        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let mut client = TcpStream::connect(listener.local_addr()?).await?;
        let (socket, _) = listener.accept().await?;
        let store = Store::new(NonZeroUsize::new(4).unwrap(), NonZeroU64::new(32).unwrap());
        store.set(b"\x00\xff", Entry::new([1], 0))?;
        store.set(b"", Entry::new([2], u64::MAX))?;
        store.set(b"expired", Entry::new([3], 1))?;
        store.set(b"solo", Entry::new([4], 0))?;
        let handler = tokio::spawn(connection_handler(socket, store, CancellationToken::new()));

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
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());

        let mut writer = TcpStream::connect(addr).await?;
        let (socket, _) = listener.accept().await?;
        let writer_handler = tokio::spawn(connection_handler(
            socket,
            Arc::clone(&store),
            CancellationToken::new(),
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
        let reader_handler =
            tokio::spawn(connection_handler(socket, store, CancellationToken::new()));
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
}
