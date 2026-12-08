use super::Reply;
use super::set::set_with_ttl;
use neru_store::Store;

pub(super) fn execute(store: &Store, key: &[u8], seconds: &[u8], value: &[u8]) -> Reply<'static> {
    set_with_ttl(
        store,
        key,
        value,
        seconds,
        1000,
        "ERR invalid expire time in 'setex' command",
    )
}

#[cfg(test)]
mod tests {
    use super::super::request;
    use neru_store::{Entry, Store};
    use std::num::{NonZeroU64, NonZeroUsize};
    use std::time::Duration;

    #[tokio::test]
    async fn setex_replaces_a_key_and_expires_it_after_one_second() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(1024).unwrap());
        store.set("k", Entry::new(&b"old"[..], 0)).unwrap();
        assert_eq!(
            request(&store, &[b"setex", b"k", b"1", b"a\x00\xff"]),
            b"+OK\r\n".as_slice(),
        );
        assert_eq!(
            request(&store, &[b"GET", b"k"]),
            b"$3\r\na\x00\xff\r\n".as_slice(),
        );

        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(request(&store, &[b"GET", b"k"]), b"$-1\r\n".as_slice());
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
                request(&store, &[b"SETEX", b"k", ttl, b"new"]),
                format!("-{message}\r\n").as_bytes(),
                "TTL: {ttl:?}",
            );
            assert_eq!(
                request(&store, &[b"GET", b"k"]),
                b"$3\r\nold\r\n".as_slice(),
            );
        }
    }
}
