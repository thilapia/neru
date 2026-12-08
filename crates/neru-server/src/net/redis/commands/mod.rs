mod del;
mod expiration;
mod get;
mod ping;
mod set;
mod setex;

use neru_store::Store;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{Array, BulkString, Error},
};

pub(super) fn execute(store: &Store, frame: BytesFrame) -> BytesFrame {
    let Array(parts) = frame else {
        return Error("ERR expected an array of bulk strings".into());
    };

    let [BulkString(command), args @ ..] = parts.as_slice() else {
        return Error("ERR expected a command name".into());
    };

    match command.as_ref() {
        name if name.eq_ignore_ascii_case(b"PING") => ping::execute(args),
        name if name.eq_ignore_ascii_case(b"GET") => get::execute(store, args),
        name if name.eq_ignore_ascii_case(b"SET") => set::execute(store, args),
        name if name.eq_ignore_ascii_case(b"SETEX") => setex::execute(store, args),
        name if name.eq_ignore_ascii_case(b"DEL") => del::execute(store, args),
        name if name.eq_ignore_ascii_case(b"EXPIRE") => expiration::expire(store, args),
        name if name.eq_ignore_ascii_case(b"TTL") => expiration::ttl(store, args),
        _ => Error("ERR unknown command".into()),
    }
}

fn parse_integer(bytes: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(bytes).ok()?;
    let digits = text.strip_prefix('-').unwrap_or(text);
    if text != "0" && (text.starts_with('+') || digits.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;
    use neru_store::Entry;
    use redis_protocol::resp2::types::BytesFrame::Integer;
    use std::num::{NonZeroU64, NonZeroUsize};

    fn request(store: &Store, parts: &[&'static [u8]]) -> BytesFrame {
        execute(
            store,
            Array(
                parts
                    .iter()
                    .map(|part| BulkString(Bytes::from_static(part)))
                    .collect(),
            ),
        )
    }

    #[test]
    fn expire_and_ttl_handle_live_expired_and_missing_keys() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(16).unwrap());
        let key = b"k\x00\xff";
        store.set(key, Entry::new([7u8], 0)).unwrap();
        store.set("expired", Entry::new([8u8], 1)).unwrap();

        assert_eq!(request(&store, &[b"TTL", key]), Integer(-1));
        assert_eq!(request(&store, &[b"TTL", b"missing"]), Integer(-2));
        assert_eq!(request(&store, &[b"TTL", b"expired"]), Integer(-2));
        assert_eq!(request(&store, &[b"eXPiRe", key, b"60"]), Integer(1));
        assert_eq!(request(&store, &[b"TTL", key]), Integer(60));
        assert_eq!(request(&store, &[b"EXPIRE", key, b"30"]), Integer(1));
        assert_eq!(request(&store, &[b"ttl", key]), Integer(30));
        assert_eq!(
            request(&store, &[b"GET", key]),
            BulkString(Bytes::from_static(&[7]))
        );
        assert_eq!(request(&store, &[b"EXPIRE", b"expired", b"60"]), Integer(0));
        assert_eq!(request(&store, &[b"EXPIRE", b"missing", b"60"]), Integer(0));
        assert_eq!(request(&store, &[b"EXPIRE", key, b"0"]), Integer(1));
        assert_eq!(request(&store, &[b"TTL", key]), Integer(-2));

        store.set(key, Entry::new([7u8], 0)).unwrap();
        assert_eq!(request(&store, &[b"EXPIRE", key, b"-1"]), Integer(1));
        assert!(store.get(key).is_none());
    }

    #[test]
    fn expire_rejects_invalid_seconds_without_changing_the_key() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(16).unwrap());
        store.set("k", Entry::new([7u8], 0)).unwrap();
        for seconds in [b"1.5".as_slice(), b"+1", b"9223372036854775808"] {
            assert_eq!(
                request(&store, &[b"EXPIRE", b"k", seconds]),
                Error("ERR value is not an integer or out of range".into()),
            );
        }
        for seconds in [
            b"9223372036854776".as_slice(),
            b"-9223372036854776",
            b"9223372036854775",
        ] {
            assert_eq!(
                request(&store, &[b"EXPIRE", b"k", seconds]),
                Error("ERR invalid expire time in 'expire' command".into()),
            );
        }
        assert!(matches!(request(&store, &[b"EXPIRE", b"k"]), Error(_)));
        assert!(matches!(request(&store, &[b"TTL"]), Error(_)));
        assert_eq!(request(&store, &[b"TTL", b"k"]), Integer(-1));
    }
}
