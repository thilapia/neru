use super::Reply;
use super::Reply::{Error, SimpleString};
use neru_store::{Entry, Store, StoreError};

pub(super) fn execute(
    store: &Store,
    key: &[u8],
    value: &[u8],
    px: Option<&[u8]>,
) -> Reply<'static> {
    match px {
        None => set_value(store, key, value, 0),
        Some(ttl) => set_with_ttl(
            store,
            key,
            value,
            ttl,
            1,
            "ERR invalid expire time in 'set' command",
        ),
    }
}

pub(super) fn set_with_ttl(
    store: &Store,
    key: &[u8],
    value: &[u8],
    ttl: &[u8],
    millis_per_unit: i64,
    invalid_expiry: &'static str,
) -> Reply<'static> {
    let Some(ttl) = super::parse_integer(ttl) else {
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

fn set_value(store: &Store, key: &[u8], value: &[u8], expires_at: u64) -> Reply<'static> {
    match store.set(key, Entry::new(value, expires_at)) {
        Ok(()) => SimpleString(b"OK"),
        Err(StoreError::MemoryLimitReached) => {
            Error("OOM command not allowed when used memory > 'maxmemory'.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::request;
    use neru_store::{Entry, Store};
    use std::num::{NonZeroU64, NonZeroUsize};
    use std::time::Duration;

    #[tokio::test]
    async fn set_px_expires_in_milliseconds() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        let key = b"k\x00\xff";
        let value = b"v\x00\xff";
        let before = chrono::Utc::now().timestamp_millis() as u64;
        assert_eq!(
            request(&store, &[b"SET", key, value, b"pX", b"750"]),
            b"+OK\r\n".as_slice(),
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
                request(&store, &[b"SET", b"k", b"new", b"PX", ttl]),
                b"-ERR invalid expire time in 'set' command\r\n".as_slice(),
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
                request(&store, &[b"SET", b"k", b"new", b"PX", ttl]),
                b"-ERR value is not an integer or out of range\r\n".as_slice(),
            );
        }
        for args in [
            &[b"SET".as_slice(), b"k", b"new", b"PX"][..],
            &[b"SET".as_slice(), b"k", b"new", b"PX", b"1", b"PX", b"1"][..],
        ] {
            assert_eq!(request(&store, args), b"-ERR syntax error\r\n".as_slice());
        }
        let entry = store.get("k").unwrap();
        assert_eq!(&**entry.value(), b"old");
        assert_eq!(entry.expires_at(), u64::MAX);

        assert_eq!(
            request(&store, &[b"SET", b"k", b"new"]),
            b"+OK\r\n".as_slice(),
        );
        assert_eq!(store.get("k").unwrap().expires_at(), 0);
    }
}
