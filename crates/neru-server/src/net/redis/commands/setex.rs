use super::set::set_value;
use neru_store::Store;
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error},
};

pub(super) fn execute(store: &Store, args: &[BytesFrame]) -> BytesFrame {
    let [BulkString(key), BulkString(seconds), BulkString(value)] = args else {
        return Error("ERR wrong number or type of arguments for 'setex' command".into());
    };

    let Some(seconds) = std::str::from_utf8(seconds)
        .ok()
        .filter(|text| {
            let digits = text.strip_prefix('-').unwrap_or(text);
            *text == "0" || (!text.starts_with('+') && !digits.starts_with('0'))
        })
        .and_then(|text| text.parse::<i64>().ok())
    else {
        return Error("ERR value is not an integer or out of range".into());
    };

    let now_ms = chrono::Utc::now().timestamp_millis().max(0);

    let Some(expires_at) = seconds
        .checked_mul(1000)
        .filter(|milliseconds| *milliseconds > 0)
        .and_then(|milliseconds| now_ms.checked_add(milliseconds))
    else {
        return Error("ERR invalid expire time in 'setex' command".into());
    };

    set_value(store, key, value, expires_at as u64)
}

#[cfg(test)]
mod tests {
    use super::super::execute;
    use super::*;
    use bytes::Bytes;
    use neru_store::Entry;
    use redis_protocol::resp2::types::BytesFrame::{Array, Null, SimpleString};
    use std::num::{NonZeroU64, NonZeroUsize};
    use std::time::Duration;

    fn request(parts: &[&[u8]]) -> BytesFrame {
        Array(
            parts
                .iter()
                .map(|part| BulkString(Bytes::copy_from_slice(part)))
                .collect(),
        )
    }

    #[tokio::test]
    async fn setex_replaces_a_key_and_expires_it_after_one_second() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        store.set("k", Entry::new(&b"old"[..], 0)).unwrap();
        assert_eq!(
            execute(&store, request(&[b"setex", b"k", b"1", b"a\x00\xff"])),
            SimpleString(Bytes::from_static(b"OK")),
        );
        assert_eq!(
            execute(&store, request(&[b"GET", b"k"])),
            BulkString(Bytes::from_static(b"a\x00\xff")),
        );

        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(execute(&store, request(&[b"GET", b"k"])), Null);
    }

    #[test]
    fn setex_rejects_invalid_ttls_without_replacing_the_key() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        store.set("k", Entry::new(&b"old"[..], 0)).unwrap();

        let invalid_expiry = "ERR invalid expire time in 'setex' command";
        let invalid_integer = "ERR value is not an integer or out of range";
        let cases: &[(&[u8], &str)] = &[
            (b"0", invalid_expiry),
            (b"-1", invalid_expiry),
            (b"9223372036854776", invalid_expiry),
            (b"9223372036854775", invalid_expiry),
            (b"9223372036854775808", invalid_integer),
            (b"1.5", invalid_integer),
            (b"+1", invalid_integer),
            (b"01", invalid_integer),
            (b"\xff", invalid_integer),
        ];
        for &(ttl, message) in cases {
            assert_eq!(
                execute(&store, request(&[b"SETEX", b"k", ttl, b"new"])),
                Error(message.to_owned().into()),
                "TTL: {ttl:?}",
            );
            assert_eq!(
                execute(&store, request(&[b"GET", b"k"])),
                BulkString(Bytes::from_static(b"old")),
            );
        }
    }
}
