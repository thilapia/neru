use super::{Reply, error};
use bytes::Bytes;
use neru_resp2::{ExpireCondition, TimeUnit};
use neru_store::{ExpireCondition as StoreCondition, Store, StoreError, Ttl};
use std::time::{Duration, UNIX_EPOCH};

/// Applies the typed expiration condition on the key's shard.
pub(super) async fn expire(
    store: &Store,
    key: Bytes,
    ttl: Duration,
    unit: TimeUnit,
    condition: ExpireCondition,
) -> Reply {
    let command = match unit {
        TimeUnit::Seconds => "expire",
        TimeUnit::Milliseconds => "pexpire",
    };

    if !relative_deadline_fits(ttl) {
        return error::store(StoreError::InvalidTtl, command);
    }

    let condition = match condition {
        ExpireCondition::Always => StoreCondition::Always,
        ExpireCondition::NoExpiry => StoreCondition::NoExpiry,
        ExpireCondition::HasExpiry => StoreCondition::HasExpiry,
        ExpireCondition::Greater { require_expiry } => StoreCondition::Greater { require_expiry },
        ExpireCondition::Less { require_expiry } => StoreCondition::Less { require_expiry },
    };

    store
        .expire_with_condition(key, ttl, condition)
        .await
        .map_or_else(
            |error| error::store(error, command),
            |applied| Reply::integer(i64::from(applied)),
        )
}

/// Reports the shard's TTL in milliseconds or Redis-rounded seconds.
pub(super) async fn ttl(store: &Store, key: Bytes, unit: TimeUnit) -> Reply {
    let command = match unit {
        TimeUnit::Seconds => "ttl",
        TimeUnit::Milliseconds => "pttl",
    };

    store.ttl(key).await.map_or_else(
        |error| error::store(error, command),
        |ttl| {
            let value = match ttl {
                Ttl::Missing => -2,
                Ttl::Persistent => -1,
                Ttl::Remaining(time) => {
                    let ms = time.as_millis();
                    let remaining = match unit {
                        TimeUnit::Milliseconds => ms,
                        TimeUnit::Seconds => (ms + 500) / 1000,
                    };

                    i64::try_from(remaining).unwrap_or(i64::MAX)
                }
            };
            Reply::integer(value)
        },
    )
}

/// Checks the signed Unix millisecond deadline imposed by the Redis protocol.
pub(super) fn relative_deadline_fits(ttl: Duration) -> bool {
    ttl.is_zero()
        || UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() + ttl.as_millis()
            <= i64::MAX as u128
}
