mod error;
mod expiration;
mod set;

use super::reply::Reply;
use bytes::{Buf, Bytes};
use neru_resp2::codec::CommandRequest;
use neru_resp2::{CommandRanges, CommandValidationError};
use neru_store::{SetExpiry, SetOptions, Store, StoreError};
use std::ops::Range;

/// Executes a validated frame on the appropriate shard and builds its reply.
pub(super) async fn execute(
    store: &Store,
    request: Result<CommandRequest, CommandValidationError>,
) -> Reply {
    let (frame, command) = match request {
        Ok(request) => request.into_parts(),
        Err(error) => return error::validation(error),
    };

    match command {
        CommandRanges::Ping { message } => {
            message.map_or(Reply::PONG, |range| Reply::echo(into_range(frame, range)))
        }
        CommandRanges::Get { key } => store
            .get(into_range(frame, key))
            .await
            .map_or_else(|error| error::store(error, "get"), Reply::value),
        CommandRanges::Set {
            key,
            value,
            expiry,
            condition,
            return_previous,
        } => {
            let options = set::options(expiry, condition, return_previous);
            set::execute(store, frame, key, value, options, "set").await
        }
        CommandRanges::SetEx { key, value, ttl } => {
            let options = SetOptions {
                expiry: SetExpiry::Relative(ttl),
                ..SetOptions::default()
            };
            set::execute(store, frame, key, value, options, "setex").await
        }
        CommandRanges::Del { keys } => delete(store, frame, keys)
            .await
            .map_or_else(|error| error::store(error, "del"), Reply::integer),
        CommandRanges::Expire {
            key,
            ttl,
            unit,
            condition,
        } => expiration::expire(store, into_range(frame, key), ttl, unit, condition).await,
        CommandRanges::Ttl { key, unit } => {
            expiration::ttl(store, into_range(frame, key), unit).await
        }
    }
}

/// Moves one `Bytes` handle to its validated subrange.
fn into_range(mut frame: Bytes, range: Range<usize>) -> Bytes {
    frame.advance(range.start);
    frame.truncate(range.len());
    frame
}

/// Deletes validated keys in order across shards, reusing the frame for the last key.
async fn delete(
    store: &Store,
    frame: Bytes,
    mut keys: Vec<Range<usize>>,
) -> Result<i64, StoreError> {
    let last = keys
        .pop()
        .expect("DEL validation requires at least one key");
    let mut deleted = 0;

    for key in keys {
        deleted += i64::from(store.del(frame.slice(key)).await?);
    }

    deleted += i64::from(store.del(into_range(frame, last)).await?);

    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::BytesMut;
    use neru_resp2::{
        Frame,
        codec::{Encoder, TokioCommandCodec},
    };
    use neru_store::{StoreConfig, Ttl};
    use std::{io::Write, num::NonZeroUsize, time::Duration};
    use tokio_util::codec::Decoder;

    async fn request(store: &Store, args: &[&[u8]]) -> Vec<u8> {
        let mut wire = Vec::new();
        write!(wire, "*{}\r\n", args.len()).unwrap();

        for arg in args {
            Encoder
                .write_frame(Frame::BulkString(Some(arg)), &mut wire)
                .unwrap();
        }

        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(wire.len()).unwrap());
        let decoded = codec
            .decode(&mut BytesMut::from(wire.as_slice()))
            .unwrap()
            .unwrap();
        execute(store, decoded).await.parts().concat()
    }

    #[tokio::test]
    async fn ttl_reports_both_units_and_distinguishes_persistent_and_missing_keys() {
        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = b"k\x00\xff";
        assert_eq!(request(&store, &[b"TTL", key]).await, b":-2\r\n");
        assert_eq!(request(&store, &[b"SET", key, b"v"]).await, b"+OK\r\n");
        assert_eq!(request(&store, &[b"PTTL", key]).await, b":-1\r\n");
        assert_eq!(request(&store, &[b"EXPIRE", key, b"60"]).await, b":1\r\n");
        assert_eq!(request(&store, &[b"TTL", key]).await, b":60\r\n");
        let reply = request(&store, &[b"PTTL", key]).await;
        let ms: u64 = std::str::from_utf8(&reply[1..reply.len() - 2])
            .unwrap()
            .parse()
            .unwrap();
        assert!((59_000..=60_000).contains(&ms));
        assert_eq!(request(&store, &[b"EXPIRE", key, b"-1"]).await, b":1\r\n");
        assert_eq!(request(&store, &[b"TTL", key]).await, b":-2\r\n");
        assert_eq!(request(&store, &[b"EXPIRE", key, b"60"]).await, b":0\r\n");
    }

    #[tokio::test]
    async fn setex_and_px_replace_then_expire_binary_values() {
        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let value = b"a\x00\xff";
        assert_eq!(request(&store, &[b"SET", b"a", b"old"]).await, b"+OK\r\n");
        assert_eq!(
            request(&store, &[b"SETEX", b"a", b"1", value]).await,
            b"+OK\r\n"
        );
        assert_eq!(
            request(&store, &[b"SET", b"b", value, b"PX", b"750"]).await,
            b"+OK\r\n"
        );
        assert_eq!(
            request(&store, &[b"GET", b"a"]).await,
            b"$3\r\na\x00\xff\r\n"
        );
        assert_eq!(
            request(&store, &[b"GET", b"b"]).await,
            b"$3\r\na\x00\xff\r\n"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(request(&store, &[b"GET", b"a"]).await, b"$-1\r\n");
        assert_eq!(request(&store, &[b"GET", b"b"]).await, b"$-1\r\n");
    }

    #[tokio::test]
    async fn bad_expirations_preserve_the_old_value_and_deadline() {
        let store = Store::start_configured(StoreConfig::default()).unwrap();
        let key = b"k";
        assert_eq!(
            request(&store, &[b"SET", key, b"old", b"EX", b"60"]).await,
            b"+OK\r\n"
        );
        let invalid_integer = b"-ERR value is not an integer or out of range\r\n";
        for ttl in [
            b"1.5".as_slice(),
            b"+1",
            b"01",
            b"9223372036854775808",
            b"\xff",
        ] {
            assert_eq!(
                request(&store, &[b"SETEX", key, ttl, b"new"]).await,
                invalid_integer
            );
            assert_eq!(
                request(&store, &[b"SET", key, b"new", b"PX", ttl]).await,
                invalid_integer
            );
            assert_eq!(
                request(&store, &[b"EXPIRE", key, ttl]).await,
                invalid_integer
            );
        }
        for ttl in [
            b"0".as_slice(),
            b"-1",
            b"9223372036854776",
            b"9223372036854775",
        ] {
            assert_eq!(
                request(&store, &[b"SETEX", key, ttl, b"new"]).await,
                b"-ERR invalid expire time in 'setex' command\r\n"
            );
        }
        for ttl in [b"0".as_slice(), b"-1", b"9223372036854775807"] {
            assert_eq!(
                request(&store, &[b"SET", key, b"new", b"PX", ttl]).await,
                b"-ERR invalid expire time in 'set' command\r\n"
            );
        }
        for ttl in [
            b"9223372036854776".as_slice(),
            b"-9223372036854776",
            b"9223372036854775",
        ] {
            assert_eq!(
                request(&store, &[b"EXPIRE", key, ttl]).await,
                b"-ERR invalid expire time in 'expire' command\r\n"
            );
        }
        assert_eq!(
            request(&store, &[b"PEXPIRE", key, b"9223372036854775807"]).await,
            b"-ERR invalid expire time in 'pexpire' command\r\n"
        );
        assert_eq!(
            request(&store, &[b"SET", key, b"new", b"PX"]).await,
            b"-ERR syntax error\r\n"
        );
        assert_eq!(request(&store, &[b"GET", key]).await, b"$3\r\nold\r\n");
        assert!(matches!(
            store.ttl(Bytes::from_static(key)).await.unwrap(),
            Ttl::Remaining(_)
        ));
        assert_eq!(request(&store, &[b"SET", key, b"new"]).await, b"+OK\r\n");
        assert_eq!(request(&store, &[b"PTTL", key]).await, b":-1\r\n");
    }
}
