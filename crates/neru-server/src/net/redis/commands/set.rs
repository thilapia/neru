use bytes::Bytes;
use neru_store::{Entry, Store, StoreError};
use redis_protocol::resp2::types::{
    BytesFrame,
    BytesFrame::{BulkString, Error, SimpleString},
};

pub(super) fn execute(store: &Store, args: &[BytesFrame]) -> BytesFrame {
    match args {
        [BulkString(key), BulkString(value)] => set_value(store, key, value, 0),
        [
            BulkString(key),
            BulkString(value),
            BulkString(option),
            BulkString(ttl),
        ] if option.eq_ignore_ascii_case(b"PX") => set_with_ttl(
            store,
            key,
            value,
            ttl,
            1,
            "ERR invalid expire time in 'set' command",
        ),
        [BulkString(_), BulkString(_), _, ..] => Error("ERR syntax error".into()),
        _ => Error("ERR expected SET key value".into()),
    }
}

pub(super) fn set_with_ttl(
    store: &Store,
    key: &[u8],
    value: &[u8],
    ttl: &[u8],
    millis_per_unit: i64,
    invalid_expiry: &'static str,
) -> BytesFrame {
    let Some(ttl) = std::str::from_utf8(ttl)
        .ok()
        .filter(|text| {
            let digits = text.strip_prefix('-').unwrap_or(text);
            *text == "0" || (!text.starts_with('+') && !digits.starts_with('0'))
        })
        .and_then(|text| text.parse::<i64>().ok())
    else {
        return Error("ERR value is not an integer or out of range".into());
    };

    let Some(expires_at) = ttl
        .checked_mul(millis_per_unit)
        .filter(|&millis| millis > 0)
        .and_then(|millis| {
            chrono::Utc::now()
                .timestamp_millis()
                .max(0)
                .checked_add(millis)
        })
    else {
        return Error(invalid_expiry.into());
    };

    set_value(store, key, value, expires_at as u64)
}

fn set_value(store: &Store, key: &[u8], value: &[u8], expires_at: u64) -> BytesFrame {
    match store.set(key, Entry::new(value, expires_at)) {
        Ok(()) => SimpleString(Bytes::from_static(b"OK")),
        Err(StoreError::MemoryLimitReached) => {
            Error("OOM command not allowed when used memory > 'maxmemory'.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::execute;
    use super::*;
    use redis_protocol::resp2::types::BytesFrame::Array;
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
    async fn set_px_expires_in_milliseconds() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        let key = b"k\x00\xff";
        let value = b"v\x00\xff";
        let before = chrono::Utc::now().timestamp_millis() as u64;
        assert_eq!(
            execute(&store, request(&[b"SET", key, value, b"pX", b"750"])),
            SimpleString(Bytes::from_static(b"OK")),
        );
        let after = chrono::Utc::now().timestamp_millis() as u64;
        let entry = store.get(key).unwrap();
        assert_eq!(&**entry.value(), value);
        assert!((before + 750..=after + 750).contains(&entry.expires_at()));

        tokio::time::sleep(Duration::from_millis(800)).await;
        assert!(store.get(key).is_none());
    }

    #[test]
    fn set_px_rejects_bad_requests_before_replacing_the_value() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        store.set("k", Entry::new(&b"old"[..], u64::MAX)).unwrap();
        for ttl in [b"0".as_slice(), b"-1", b"9223372036854775807"] {
            assert_eq!(
                execute(&store, request(&[b"SET", b"k", b"new", b"PX", ttl])),
                Error("ERR invalid expire time in 'set' command".into()),
            );
        }
        for ttl in [
            b"1.5".as_slice(),
            b"+1",
            b"01",
            b"9223372036854775808",
            b"\xff",
        ] {
            assert_eq!(
                execute(&store, request(&[b"SET", b"k", b"new", b"PX", ttl])),
                Error("ERR value is not an integer or out of range".into()),
            );
        }
        for args in [
            &[b"SET".as_slice(), b"k", b"new", b"PX"][..],
            &[b"SET".as_slice(), b"k", b"new", b"PX", b"1", b"PX", b"1"][..],
        ] {
            assert!(matches!(execute(&store, request(args)), Error(_)));
        }
        let entry = store.get("k").unwrap();
        assert_eq!(&**entry.value(), b"old");
        assert_eq!(entry.expires_at(), u64::MAX);

        assert_eq!(
            execute(&store, request(&[b"SET", b"k", b"new"])),
            SimpleString(Bytes::from_static(b"OK")),
        );
        assert_eq!(store.get("k").unwrap().expires_at(), 0);
    }
}
