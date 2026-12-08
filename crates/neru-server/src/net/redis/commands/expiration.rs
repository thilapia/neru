use super::Reply;
use super::Reply::{Error, Integer};
use neru_store::{Store, Ttl};
use std::num::NonZeroU64;

pub(super) fn expire(store: &Store, key: &[u8], seconds: &[u8]) -> Reply<'static> {
    let Some(seconds) = super::parse_integer(seconds) else {
        return Error("ERR value is not an integer or out of range".into());
    };

    let Some(millis) = seconds.checked_mul(1000) else {
        return Error("ERR invalid expire time in 'expire' command".into());
    };

    if millis <= 0 {
        return Integer(i64::from(store.del(key)));
    }

    let now_ms = chrono::Utc::now().timestamp_millis().max(0);
    let Some(deadline) = now_ms
        .checked_add(millis)
        .and_then(|deadline| NonZeroU64::new(deadline as u64))
    else {
        return Error("ERR invalid expire time in 'expire' command".into());
    };

    Integer(i64::from(store.expire_at(key, deadline)))
}

pub(super) fn ttl(store: &Store, key: &[u8]) -> Reply<'static> {
    Integer(match store.ttl(key) {
        Ttl::Missing => -2,
        Ttl::Persistent => -1,
        // Round to the nearest second without overflowing on a u64 deadline.
        Ttl::RemainingMillis(ms) => (ms / 1000 + u64::from(ms % 1000 >= 500)) as i64,
    })
}
