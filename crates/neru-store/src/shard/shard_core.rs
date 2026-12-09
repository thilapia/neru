use super::budget::ShardBudget;
use crate::shard::ExpirationIndex;
use crate::storage::{ChargedBacking, Ttl};
use crate::{Entry, ReadLease, ShardStats, StoreConfig, StoreError};
use ahash::RandomState;
use bytes::Bytes;
use std::collections::HashMap;
use std::time::Duration;

/// All the entries owned by a single shard.
pub(crate) struct ShardCore {
    /// Resident entries indexed by binary key, including entries awaiting purge.
    entries: HashMap<Bytes, Entry, RandomState>,

    /// One scheduled deadline per resident entry with an expiration.
    expirations: ExpirationIndex,

    /// Capacity accounting for resident and leased backing storage.
    budget: ShardBudget,

    /// Maximum entries removed by a single expiration pass.
    expiration_batch_limit: usize,
}

impl ShardCore {
    /// Creates an empty shard with the configured backing and maintenance limits.
    pub(crate) fn with_config(config: StoreConfig) -> Self {
        Self {
            entries: HashMap::with_hasher(RandomState::new()),
            expirations: ExpirationIndex::default(),
            budget: ShardBudget::new(config.byte_limit_per_shard),
            expiration_batch_limit: config.expiration_batch_limit.get(),
        }
    }

    /// Removes one configured batch of expired entries.
    pub(super) fn purge_due(&mut self, now: Duration) {
        self.purge_expired(now, self.expiration_batch_limit);
    }

    /// Creates or updates an entry, with one bounded purge on admission failure.
    pub(crate) fn set(
        &mut self,
        key: Bytes,
        value: Bytes,
        expires_at: Option<Duration>,
        now: Duration,
    ) -> Result<(), StoreError> {
        let required = |is_insert| {
            let key_bytes = if is_insert { key.len() as u64 } else { 0 };
            key_bytes
                .checked_add(value.len() as u64)
                .ok_or(StoreError::MemoryLimitReached)
        };
        let mut existing = self.entries.get_key_value(key.as_ref());
        if !self.budget.try_reserve(required(existing.is_none())?) {
            self.purge_due(now);

            existing = self.entries.get_key_value(key.as_ref());
            if !self.budget.try_reserve(required(existing.is_none())?) {
                return Err(StoreError::MemoryLimitReached);
            }
        }

        let key = if existing.is_some() {
            key
        } else {
            ChargedBacking::copy_from_slice(key.as_ref(), self.budget.returned())
        };
        let value = ChargedBacking::copy_from_slice(value.as_ref(), self.budget.returned());

        if let Some((stored_key, entry)) = existing
            && let Some(old_deadline) = entry.deadline()
        {
            self.expirations.remove(old_deadline, stored_key.as_ref());
        }

        if let Some(deadline) = expires_at {
            let indexed_key = existing.map_or(&key, |(stored_key, _)| stored_key);
            self.expirations.insert(deadline, indexed_key.clone());
        }

        self.entries
            .insert(key, Entry::with_deadline(value, expires_at));
        Ok(())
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
        let Some(entry) = self.entries.remove(key) else {
            return false;
        };

        if let Some(deadline) = entry.deadline() {
            self.expirations.remove(deadline, key);
        }

        entry.is_live_at(now)
    }

    /// Read the TTL for an entry.
    pub(crate) fn ttl(&self, key: &[u8], now: Duration) -> Ttl {
        self.entries
            .get(key)
            .map_or(Ttl::Missing, |entry| entry.ttl_at(now))
    }

    /// Set the expiration of an entry, if not already removed or expired.
    pub(crate) fn expire_at(&mut self, key: &[u8], now: Duration, deadline: Duration) -> bool {
        let Some((stored_key, entry)) = self.entries.get_key_value(key) else {
            return false;
        };

        if !entry.is_live_at(now) {
            return false;
        }

        if let Some(old_deadline) = entry.deadline() {
            self.expirations.remove(old_deadline, stored_key);
        }

        self.expirations.insert(deadline, stored_key.clone());
        self.entries
            .get_mut(key)
            .expect("the entry was present and the map has not changed")
            .set_deadline(deadline);

        true
    }

    /// Removes up to `limit` entries due at or before `now` and returns the count removed.
    pub(crate) fn purge_expired(&mut self, now: Duration, limit: usize) -> usize {
        let mut removed = 0;

        for _ in 0..limit {
            let Some((deadline, key)) = self.expirations.pop_due(now) else {
                break;
            };

            let entry = self.entries.remove(key.as_ref());
            debug_assert_eq!(entry.as_ref().and_then(Entry::deadline), Some(deadline));
            removed += usize::from(entry.is_some());
        }

        removed
    }

    /// Returns the earliest expiration deadline, or [None] if no expirations are scheduled.
    pub(crate) fn next_deadline(&self) -> Option<Duration> {
        self.expirations.next_deadline()
    }

    /// Applies byte credits and reports the resident entry count and backing usage.
    pub(crate) fn stats(&mut self) -> ShardStats {
        let (charged_bytes, byte_limit) = self.budget.usage();

        ShardStats {
            byte_limit,
            charged_bytes,
            resident_entries: self.entries.len(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;

    fn shard_with_limit(byte_limit_per_shard: NonZeroU64) -> ShardCore {
        ShardCore::with_config(StoreConfig {
            byte_limit_per_shard,
            ..StoreConfig::default()
        })
    }

    #[test]
    fn admission_reclaims_only_one_configured_expiration_batch() {
        use std::num::NonZeroUsize;

        let mut shard = ShardCore::with_config(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(4).unwrap(),
            expiration_batch_limit: NonZeroUsize::MIN,
            ..StoreConfig::default()
        });
        let deadline = Duration::from_secs(1);
        for key in [b"a", b"b"] {
            shard
                .set(
                    Bytes::from_static(key),
                    Bytes::from_static(b"x"),
                    Some(deadline),
                    Duration::ZERO,
                )
                .unwrap();
        }

        assert!(matches!(
            shard.set(
                Bytes::from_static(b"c"),
                Bytes::from_static(b"xx"),
                None,
                deadline
            ),
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(shard.stats().resident_entries, 1);
        assert_eq!(shard.stats().charged_bytes, 2);
    }

    #[test]
    fn replacing_a_binary_key_preserves_an_earlier_lease() {
        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let key = b"\x00\xff";

        assert!(shard.get(key, Duration::ZERO).is_none());

        shard
            .set(
                Bytes::from_static(key),
                Bytes::from_static(b"first"),
                None,
                Duration::ZERO,
            )
            .unwrap();
        let earlier = shard.get(key, Duration::ZERO).unwrap();

        shard
            .set(
                Bytes::from_static(key),
                Bytes::from_static(b"second"),
                None,
                Duration::ZERO,
            )
            .unwrap();

        assert_eq!(shard.get(key, Duration::ZERO).unwrap().as_ref(), b"second");
        assert_eq!(earlier.as_ref(), b"first");
    }

    #[test]
    fn a_key_is_absent_at_its_deadline_but_an_earlier_lease_survives() {
        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let key = Bytes::from_static(b"session");
        let deadline = Duration::from_secs(10);

        shard
            .set(
                key.clone(),
                Bytes::from_static(b"token"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();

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

    #[test]
    fn expire_replaces_a_live_deadline_without_reviving_an_expired_key() {
        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let key = Bytes::from_static(b"session");
        let original = Duration::from_secs(10);
        let replacement = Duration::from_secs(20);

        shard
            .set(
                key.clone(),
                Bytes::from_static(b"value"),
                Some(original),
                Duration::ZERO,
            )
            .unwrap();

        assert!(shard.expire_at(&key, Duration::from_secs(5), replacement));
        assert_eq!(
            shard.ttl(&key, original),
            Ttl::Remaining(Duration::from_secs(10)),
        );

        assert!(!shard.expire_at(&key, replacement, Duration::from_secs(30)));
        assert!(shard.get(&key, replacement).is_none());
    }

    #[test]
    fn purge_is_bounded_and_preserves_an_overwrite_without_ttl() {
        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let deadline = Duration::from_secs(5);
        let key = Bytes::from_static(b"overwritten");

        shard
            .set(
                key.clone(),
                Bytes::from_static(b"old"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();
        shard
            .set(
                key.clone(),
                Bytes::from_static(b"new"),
                None,
                Duration::ZERO,
            )
            .unwrap();

        for due_key in [b"a", b"b"] {
            shard
                .set(
                    Bytes::from_static(due_key),
                    Bytes::from_static(b"due"),
                    Some(deadline),
                    Duration::ZERO,
                )
                .unwrap();
        }

        assert_eq!(shard.purge_expired(deadline, 1), 1);
        assert_eq!(shard.entries.len(), 2);

        assert_eq!(shard.purge_expired(deadline, 1), 1);
        assert_eq!(shard.entries.len(), 1);

        assert_eq!(shard.get(&key, deadline).unwrap().as_ref(), b"new");
    }

    #[test]
    fn rejected_overwrite_keeps_the_value_and_expiration() {
        let mut shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let key = Bytes::from_static(b"k");
        let deadline = Duration::from_secs(5);
        shard
            .set(
                key.clone(),
                Bytes::from_static(b"first"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();

        assert!(matches!(
            shard.set(
                key.clone(),
                Bytes::from_static(b"next"),
                None,
                Duration::ZERO
            ),
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(shard.get(&key, Duration::ZERO).unwrap().as_ref(), b"first");
        assert_eq!(shard.ttl(&key, Duration::ZERO), Ttl::Remaining(deadline));
        assert_eq!(shard.purge_expired(deadline, 1), 1);
    }

    #[test]
    fn write_under_pressure_reclaims_an_expired_key_and_charges_the_reinsert() {
        let mut shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let key = Bytes::from_static(b"k");
        let deadline = Duration::from_secs(5);
        shard
            .set(
                key.clone(),
                Bytes::from_static(b"first"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();

        shard
            .set(key.clone(), Bytes::from_static(b"hello"), None, deadline)
            .unwrap();

        assert_eq!(shard.get(&key, deadline).unwrap().as_ref(), b"hello");
        assert_eq!(shard.ttl(&key, deadline), Ttl::Persistent);
        assert_eq!(shard.stats().charged_bytes, 6);
    }

    #[test]
    fn write_under_pressure_cannot_reuse_expired_bytes_held_by_a_lease() {
        let mut shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let key = Bytes::from_static(b"k");
        let deadline = Duration::from_secs(5);
        shard
            .set(
                key.clone(),
                Bytes::from_static(b"first"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();
        let lease = shard.get(&key, Duration::ZERO).unwrap();

        assert!(matches!(
            shard.set(key.clone(), Bytes::from_static(b"hello"), None, deadline),
            Err(StoreError::MemoryLimitReached)
        ));
        assert!(shard.get(&key, deadline).is_none());
        assert_eq!(shard.stats().resident_entries, 0);
        assert_eq!(shard.stats().charged_bytes, 5);
        assert_eq!(lease.as_ref(), b"first");

        drop(lease);
        shard
            .set(key, Bytes::from_static(b"hello"), None, deadline)
            .unwrap();
        assert_eq!(shard.stats().charged_bytes, 6);
    }

    #[test]
    fn stats_count_expired_entries_until_they_are_purged() {
        let mut shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let key = Bytes::from_static(b"k");
        let deadline = Duration::from_secs(5);
        shard
            .set(
                key.clone(),
                Bytes::from_static(b"value"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();

        assert!(shard.get(&key, deadline).is_none());
        let before_purge = shard.stats();
        assert_eq!(before_purge.resident_entries, 1);
        assert_eq!(before_purge.charged_bytes, 6);

        assert_eq!(shard.purge_expired(deadline, 1), 1);
        let after_purge = shard.stats();
        assert_eq!(after_purge.resident_entries, 0);
        assert_eq!(after_purge.charged_bytes, 0);
    }

    #[test]
    fn idle_worker_releases_the_charged_key_and_value() {
        use crate::shard::{ShardCommand, shard_worker::run_shard_loop};
        use crossfire::{mpsc, spsc};
        use std::{sync::atomic::Ordering, thread, time::Instant};

        let shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let returned = shard.budget.returned();
        let (sender, inbox) = mpsc::bounded_blocking(1);
        let worker = thread::spawn(move || run_shard_loop(inbox, shard));
        let (reply, completion) = spsc::bounded_blocking(1);
        let timeout = Duration::from_secs(2);

        assert!(
            sender
                .send_timeout(
                    ShardCommand::Set {
                        key: Bytes::from_static(b"k"),
                        value: Bytes::from_static(b"hello"),
                        ttl: Some(Duration::from_millis(20)),
                        reply,
                    },
                    timeout
                )
                .is_ok()
        );
        completion.recv_timeout(timeout).unwrap().unwrap();

        let start = Instant::now();
        while returned.load(Ordering::Relaxed) < 6 && start.elapsed() < timeout {
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(returned.load(Ordering::Relaxed), 6);

        drop(sender);
        worker.join().unwrap();
    }
}
