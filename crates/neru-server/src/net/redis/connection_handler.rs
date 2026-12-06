use super::commands::execute;
use futures_util::SinkExt;
use neru_store::Store;
use redis_protocol::codec::Resp2;
use redis_protocol::error::RedisProtocolError;
use redis_protocol::resp2::types::BytesFrame;
use std::sync::Arc;
use tokio::net::TcpStream;
use tokio_stream::StreamExt;
use tokio_util::codec::Framed;
use tokio_util::sync::CancellationToken;

pub(super) async fn connection_handler(
    stream: TcpStream,
    store: Arc<Store>,
    shutdown: CancellationToken,
) -> Result<(), RedisProtocolError> {
    let mut connection = Framed::new(stream, Resp2::default());

    loop {
        let frame = tokio::select! {
            biased;
            _ = shutdown.cancelled() => break,
            frame = connection.try_next() => frame?,
        };

        let Some(frame) = frame else {
            break;
        };

        // Once a command has started, finish sending its reply before checking shutdown.
        connection.send(execute(&store, frame)).await?;
    }

    SinkExt::<BytesFrame>::close(&mut connection).await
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
