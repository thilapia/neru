use crate::storage::Ttl;
use crate::{Entry, ReadLease};
use ahash::RandomState;
use bytes::Bytes;
use std::collections::HashMap;
use std::time::Duration;

/// All the entries owned by a single shard.
pub(crate) struct ShardCore {
    entries: HashMap<Bytes, Entry, RandomState>,
}

impl ShardCore {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::with_hasher(RandomState::new()),
        }
    }

    /// Create or update an entry in the shard.
    pub(crate) fn set(&mut self, key: Bytes, value: Bytes, expires_at: Option<Duration>) {
        self.entries
            .insert(key, Entry::with_deadline(value, expires_at));
    }

    /// Get a read lease for a value, if the key is present and the TTL has not expired.
    pub(crate) fn get(&self, key: &[u8], now: Duration) -> Option<ReadLease> {
        self.entries
            .get(key)
            .filter(|entry| entry.is_live_at(now))
            .map(Entry::lease)
    }

    /// Deletes an existing value associated with a key.
    pub(crate) fn del(&mut self, key: &[u8], now: Duration) -> bool {
        self.entries
            .remove(key)
            .is_some_and(|entry| entry.is_live_at(now))
    }

    /// Read the TTL for an entry.
    pub(crate) fn ttl(&self, key: &[u8], now: Duration) -> Ttl {
        self.entries
            .get(key)
            .map_or(Ttl::Missing, |entry| entry.ttl_at(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_binary_key_preserves_an_earlier_lease() {
        let mut shard = ShardCore::new();
        let key = b"\x00\xff";

        assert!(shard.get(key, Duration::ZERO).is_none());

        shard.set(Bytes::from_static(key), Bytes::from_static(b"first"), None);
        let earlier = shard.get(key, Duration::ZERO).unwrap();

        shard.set(Bytes::from_static(key), Bytes::from_static(b"second"), None);

        assert_eq!(shard.get(key, Duration::ZERO).unwrap().as_ref(), b"second");
        assert_eq!(earlier.as_ref(), b"first");
    }

    #[test]
    fn a_key_is_absent_at_its_deadline_but_an_earlier_lease_survives() {
        let mut shard = ShardCore::new();
        let key = Bytes::from_static(b"session");
        let deadline = Duration::from_secs(10);

        shard.set(key.clone(), Bytes::from_static(b"token"), Some(deadline));

        let before = deadline - Duration::from_millis(1);
        let lease = shard.get(&key, before).unwrap();

        assert_eq!(
            shard.ttl(&key, before),
            Ttl::Remaining(Duration::from_millis(1))
        );
        assert_eq!(shard.ttl(&key, deadline), Ttl::Missing);
        assert!(shard.get(&key, deadline).is_none());
        assert!(!shard.del(&key, deadline));
        assert_eq!(lease.as_ref(), b"token");
    }
}
