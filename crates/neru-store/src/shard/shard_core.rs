use super::budget::ShardBudget;
use super::clock::Clock;
use crate::shard::ExpirationIndex;
use crate::storage::{ChargedBacking, Ttl};
use crate::{
    Entry, EvictionPolicy, ExpireCondition, ReadLease, SetCondition, SetExpiry, SetOptions,
    SetOutcome, ShardStats, StoreConfig, StoreError,
};
use ahash::RandomState;
use bytes::Bytes;
use std::collections::{HashMap, TryReserveError};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, SystemTime};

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

    /// Maximum wait before reconsidering a scheduled deadline.
    pub(super) maintenance_interval: Duration,

    /// Second-chance state for shards configured to evict live keys.
    clock: Option<Clock>,

    /// Entries removed by expiration passes since startup.
    expired_entries: u64,

    /// Live entries removed under write pressure since startup.
    evicted_entries: u64,

    /// Writes rejected by the backing-byte limit since startup.
    rejected_writes: u64,
}

impl ShardCore {
    /// Creates an empty shard with the configured backing and maintenance limits.
    pub(crate) fn with_config(config: StoreConfig) -> Self {
        Self {
            entries: HashMap::with_hasher(RandomState::new()),
            expirations: ExpirationIndex::default(),
            budget: ShardBudget::new(config.byte_limit_per_shard),
            expiration_batch_limit: config.expiration_batch_limit.get(),
            maintenance_interval: Duration::from_millis(
                config.maintenance_interval_ms.get().into(),
            ),
            clock: match config.eviction_policy {
                EvictionPolicy::NoEviction => None,
                EvictionPolicy::Clock => Some(Clock::new(config.eviction_scan_limit)),
            },
            expired_entries: 0,
            evicted_entries: 0,
            rejected_writes: 0,
        }
    }

    /// Reserves indexing capacity without charging the backing-byte budget.
    pub(super) fn try_reserve_entries(&mut self, additional: usize) -> Result<(), TryReserveError> {
        self.entries.try_reserve(additional)?;
        if let Some(clock) = &mut self.clock {
            clock.try_reserve(additional)?;
        }

        Ok(())
    }

    /// Removes one configured batch of expired entries.
    pub(super) fn purge_due(&mut self, now: Duration) {
        self.purge_expired(now, self.expiration_batch_limit);
    }

    /// Evaluates SET options and applies the admitted write without leaving the shard.
    pub(super) fn set_with_options(
        &mut self,
        key: impl AsRef<[u8]>,
        value: impl AsRef<[u8]>,
        options: SetOptions,
        now: Duration,
        wall_time: impl FnOnce() -> SystemTime,
    ) -> Result<SetOutcome, StoreError> {
        let key = key.as_ref();
        let live = if options.condition != SetCondition::Always
            || options.return_previous
            || options.expiry == SetExpiry::Keep
        {
            self.entries.get(key).filter(|entry| entry.is_live_at(now))
        } else {
            None
        };
        let expires_at = options
            .expiry
            .deadline(now, live.and_then(Entry::deadline), wall_time)?;
        let applied = match options.condition {
            SetCondition::Always => true,
            SetCondition::IfMissing => live.is_none(),
            SetCondition::IfPresent => live.is_some(),
        };
        let previous = if options.return_previous {
            live.map(Entry::lease)
        } else {
            None
        };

        if applied {
            if expires_at.is_some_and(|deadline| deadline <= now) {
                self.del(key, now);
            } else {
                self.set(key, value, expires_at, now)?;
            }
        }

        Ok(SetOutcome { applied, previous })
    }

    /// Creates or updates an entry, reclaiming expired entries before optional live eviction.
    pub(crate) fn set(
        &mut self,
        key: impl AsRef<[u8]>,
        value: impl AsRef<[u8]>,
        expires_at: Option<Duration>,
        now: Duration,
    ) -> Result<(), StoreError> {
        let value = value.as_ref();
        let result = self.try_set(
            key.as_ref(),
            value.len(),
            expires_at,
            Some(now),
            |returned| Entry::copy_charged(value, returned, expires_at),
        );
        self.record_write_result(result)
    }

    fn record_write_result(&mut self, result: Result<(), StoreError>) -> Result<(), StoreError> {
        if matches!(result, Err(StoreError::MemoryLimitReached)) {
            self.rejected_writes = self.rejected_writes.saturating_add(1);
        }

        result
    }

    /// Writes a persistent value if its backing fits without reclamation.
    pub(crate) fn try_set_inline(&mut self, key: &[u8], value: &[u8]) -> bool {
        self.try_set(key, value.len(), None, None, |returned| {
            Entry::copy_charged(value, returned, None)
        })
        .is_ok()
    }

    /// Reuses exclusive backing only if an ordinary replacement would fit without reclamation.
    pub(crate) fn try_reuse_value(&mut self, key: &[u8], value: &[u8]) -> bool {
        if self.clock.is_some() {
            return false;
        }
        let (used, limit) = self.budget.usage();
        value.len() as u64 <= limit - used
            && self
                .entries
                .get_mut(key)
                .is_some_and(|entry| entry.try_overwrite(value))
    }

    /// Transfers an already compact value once admission has succeeded.
    pub(crate) fn set_prepared(
        &mut self,
        key: &[u8],
        value: &mut Box<[u8]>,
        reclaim_at: Option<Duration>,
    ) -> Result<(), StoreError> {
        let result = self.try_set(key, value.len(), None, reclaim_at, |returned| {
            Entry::own_charged(std::mem::take(value), returned, None)
        });
        if reclaim_at.is_some() {
            return self.record_write_result(result);
        }
        result
    }

    /// Reserves backing and publishes the value and deadline on success.
    fn try_set(
        &mut self,
        key: &[u8],
        value_len: usize,
        expires_at: Option<Duration>,
        reclaim_at: Option<Duration>,
        build_entry: impl FnOnce(Arc<AtomicU64>) -> Entry,
    ) -> Result<(), StoreError> {
        let required = |is_insert| {
            let key_bytes = if is_insert { key.len() as u64 } else { 0 };
            key_bytes
                .checked_add(value_len as u64)
                .ok_or(StoreError::MemoryLimitReached)
        };
        let mut existing = self.entries.get_key_value(key);
        if !self.budget.try_reserve(required(existing.is_none())?) {
            let now = reclaim_at.ok_or(StoreError::MemoryLimitReached)?;
            self.purge_due(now);

            existing = self.entries.get_key_value(key);
            let bytes = required(existing.is_none())?;
            if !self.budget.try_reserve(bytes) {
                self.evict_for_write(key, bytes, now)?;
                existing = self.entries.get_key_value(key);
            }
        }

        let new_key = existing
            .is_none()
            .then(|| ChargedBacking::copy_key(key, self.budget.returned()));
        let stored_key = existing
            .map(|(key, _)| key)
            .or(new_key.as_ref())
            .expect("the write has a resident or freshly allocated key");

        if let Some(old_deadline) = existing.and_then(|(_, entry)| entry.deadline()) {
            self.expirations.remove(old_deadline, key);
        }

        if let Some(deadline) = expires_at {
            self.expirations.insert(deadline, stored_key.clone());
        }

        let mut replacement = build_entry(self.budget.returned());
        if let Some(clock) = &mut self.clock {
            replacement.clock_slot = Some(match existing.and_then(|(_, entry)| entry.clock_slot) {
                Some(slot) => {
                    clock.touch(slot);
                    slot
                }
                None => clock.insert(stored_key.clone()),
            });
        }
        if let Some(new_key) = new_key {
            self.entries.insert(new_key, replacement);
        } else {
            *self.entries.get_mut(key).expect("the key remains resident") = replacement;
        }
        Ok(())
    }

    /// Reserves a failed write by removing a complete plan of reclaimable live keys.
    fn evict_for_write(&mut self, key: &[u8], bytes: u64, now: Duration) -> Result<(), StoreError> {
        if self.next_deadline().is_some_and(|deadline| deadline <= now) {
            return Err(StoreError::MemoryLimitReached);
        }

        let clock = self.clock.as_mut().ok_or(StoreError::MemoryLimitReached)?;
        let (charged, limit) = self.budget.usage();
        if bytes > limit {
            return Err(StoreError::MemoryLimitReached);
        }

        let needed = bytes.saturating_sub(limit - charged);
        let victims = clock
            .plan(needed, |candidate| {
                if candidate == key {
                    return None;
                }
                let entry = self.entries.get(candidate)?;
                if entry.has_outstanding_leases() {
                    return None;
                }
                let size = candidate.len() as u64 + entry.value_len() as u64;
                (size != 0).then_some(size)
            })
            .ok_or(StoreError::MemoryLimitReached)?;

        for victim in victims {
            if self.del(victim.as_ref(), now) {
                self.evicted_entries = self.evicted_entries.saturating_add(1);
            }
        }

        assert!(
            self.budget.try_reserve(bytes),
            "eviction plans must release enough backing for the write"
        );

        Ok(())
    }

    /// Get a read lease for a value, if the key is present and the TTL has not expired.
    pub(crate) fn get(&self, key: &[u8], now: Duration) -> Option<ReadLease> {
        let entry = self
            .entries
            .get(key)
            .filter(|entry| entry.is_live_at(now))?;

        if let (Some(clock), Some(slot)) = (&self.clock, entry.clock_slot) {
            clock.touch(slot);
        }

        Some(entry.lease())
    }

    pub(crate) fn contains_resident(&self, key: &[u8]) -> bool {
        self.entries.contains_key(key)
    }

    /// Deletes an existing value associated with a key.
    pub(crate) fn del(&mut self, key: &[u8], now: Duration) -> bool {
        let Some(entry) = self.remove_resident(key) else {
            return false;
        };

        if let Some(deadline) = entry.deadline() {
            self.expirations.remove(deadline, key);
        }

        entry.is_live_at(now)
    }

    /// Removes a map entry and keeps the CLOCK slot indices current.
    fn remove_resident(&mut self, key: &[u8]) -> Option<Entry> {
        let entry = self.entries.remove(key)?;

        if let (Some(clock), Some(slot)) = (&mut self.clock, entry.clock_slot)
            && let Some(moved_key) = clock.remove(slot)
        {
            self.entries
                .get_mut(moved_key)
                .expect("moved CLOCK slots must have a resident entry")
                .clock_slot = Some(slot);
        }

        Some(entry)
    }

    /// Read the TTL for an entry.
    pub(crate) fn ttl(&self, key: &[u8], now: Duration) -> Ttl {
        self.entries
            .get(key)
            .map_or(Ttl::Missing, |entry| entry.ttl_at(now))
    }

    /// Updates or removes a live key if its existing deadline meets the condition.
    pub(super) fn expire_at(
        &mut self,
        key: &[u8],
        now: Duration,
        deadline: Duration,
        condition: ExpireCondition,
    ) -> bool {
        let Some((stored_key, entry)) = self.entries.get_key_value(key) else {
            return false;
        };

        if !entry.is_live_at(now) || !condition.allows(entry.deadline(), deadline) {
            return false;
        }

        if deadline <= now {
            return self.del(key, now);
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

            let entry = self.remove_resident(key.as_ref());
            debug_assert_eq!(entry.as_ref().and_then(Entry::deadline), Some(deadline));
            removed += usize::from(entry.is_some());
        }

        self.expired_entries = self.expired_entries.saturating_add(removed as u64);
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
            expired_entries: self.expired_entries,
            evicted_entries: self.evicted_entries,
            rejected_writes: self.rejected_writes,
            queued_request_bytes: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;
    use std::time::UNIX_EPOCH;

    #[test]
    fn conditional_expire_compares_live_deadlines_before_mutating() {
        use crate::ExpireCondition::{Greater, HasExpiry, Less, NoExpiry};

        let now = Duration::from_secs(5);
        let old = Duration::from_secs(10);
        let earlier = Duration::from_secs(7);
        let later = Duration::from_secs(12);
        for (stored, deadline, condition, applied) in [
            (None, later, NoExpiry, true),
            (Some(old), later, NoExpiry, false),
            (None, later, HasExpiry, false),
            (Some(old), later, HasExpiry, true),
            (
                None,
                later,
                Greater {
                    require_expiry: false,
                },
                false,
            ),
            (
                None,
                later,
                Less {
                    require_expiry: false,
                },
                true,
            ),
            (
                None,
                later,
                Less {
                    require_expiry: true,
                },
                false,
            ),
            (
                Some(old),
                later,
                Greater {
                    require_expiry: true,
                },
                true,
            ),
            (
                Some(old),
                old,
                Greater {
                    require_expiry: false,
                },
                false,
            ),
            (
                Some(old),
                old,
                Less {
                    require_expiry: false,
                },
                false,
            ),
            (
                Some(old),
                earlier,
                Less {
                    require_expiry: true,
                },
                true,
            ),
        ] {
            let mut shard = shard_with_limit(NonZeroU64::MAX);
            let key = Bytes::from_static(b"k");
            shard
                .set(
                    key.clone(),
                    Bytes::from_static(b"v"),
                    stored,
                    Duration::ZERO,
                )
                .unwrap();

            assert_eq!(shard.expire_at(&key, now, deadline, condition), applied);
            let expected = if applied { Some(deadline) } else { stored };
            assert_eq!(
                shard.ttl(&key, now),
                expected.map_or(Ttl::Persistent, |deadline| Ttl::Remaining(deadline - now))
            );
        }
    }

    #[test]
    fn conditional_set_keeps_deadline_and_returns_the_previous_value() {
        use crate::{SetCondition, SetExpiry, SetOptions};

        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let key = Bytes::from_static(b"k");
        let deadline = Duration::from_secs(10);
        let now = Duration::from_secs(5);
        let options = SetOptions {
            condition: SetCondition::IfPresent,
            expiry: SetExpiry::Keep,
            return_previous: true,
        };
        let missing = shard
            .set_with_options(
                key.clone(),
                Bytes::from_static(b"new"),
                options,
                now,
                || UNIX_EPOCH,
            )
            .unwrap();
        assert!(!missing.applied);
        assert!(missing.previous.is_none());

        shard
            .set(
                key.clone(),
                Bytes::from_static(b"old"),
                Some(deadline),
                Duration::ZERO,
            )
            .unwrap();
        let result = shard
            .set_with_options(
                key.clone(),
                Bytes::from_static(b"new"),
                options,
                now,
                || UNIX_EPOCH,
            )
            .unwrap();
        assert!(result.applied);
        assert_eq!(result.previous.unwrap().as_ref(), b"old");
        assert_eq!(shard.get(&key, now).unwrap().as_ref(), b"new");
        assert_eq!(shard.ttl(&key, now), Ttl::Remaining(deadline - now));
        assert_eq!(shard.purge_expired(deadline, 1), 1);
    }

    #[test]
    fn absolute_set_translates_the_deadline_and_can_expire_immediately() {
        use crate::{SetCondition, SetExpiry, SetOptions};

        let mut shard = shard_with_limit(NonZeroU64::MAX);
        let key = Bytes::from_static(b"k");
        let now = Duration::from_secs(5);
        let wall = || UNIX_EPOCH + Duration::from_secs(100);
        let outcome = shard
            .set_with_options(
                key.clone(),
                Bytes::from_static(b"old"),
                SetOptions {
                    expiry: SetExpiry::UnixTime(Duration::from_secs(102)),
                    ..SetOptions::default()
                },
                now,
                wall,
            )
            .unwrap();
        assert!(outcome.applied);
        assert_eq!(shard.ttl(&key, now), Ttl::Remaining(Duration::from_secs(2)));

        let old = shard
            .set_with_options(
                key.clone(),
                Bytes::from_static(b"unused"),
                SetOptions {
                    condition: SetCondition::IfPresent,
                    expiry: SetExpiry::UnixTime(Duration::from_secs(100)),
                    return_previous: true,
                },
                now,
                wall,
            )
            .unwrap();
        assert!(old.applied);
        assert_eq!(old.previous.unwrap().as_ref(), b"old");
        assert!(shard.get(&key, now).is_none());
        assert_eq!(shard.stats().charged_bytes, 0);
    }

    fn shard_with_limit(byte_limit_per_shard: NonZeroU64) -> ShardCore {
        ShardCore::with_config(StoreConfig {
            byte_limit_per_shard,
            ..StoreConfig::default()
        })
    }

    #[test]
    fn clock_scan_limit_defers_a_recently_read_victim() {
        let mut shard = ShardCore::with_config(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(2).unwrap(),
            eviction_policy: EvictionPolicy::Clock,
            eviction_scan_limit: std::num::NonZeroUsize::MIN,
            ..StoreConfig::default()
        });
        let key = Bytes::from_static(b"a");
        let incoming = Bytes::from_static(b"b");
        let value = Bytes::from_static(b"x");
        let now = Duration::ZERO;

        shard.set(key.clone(), value.clone(), None, now).unwrap();
        drop(shard.get(&key, now).unwrap());
        assert!(matches!(
            shard.set(incoming.clone(), value.clone(), None, now),
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(shard.stats().resident_entries, 1);

        shard.set(incoming, value, None, now).unwrap();
        assert!(shard.get(&key, now).is_none());
    }

    #[test]
    fn clock_does_not_count_the_overwrite_target_as_a_victim() {
        let mut shard = ShardCore::with_config(StoreConfig {
            byte_limit_per_shard: NonZeroU64::new(5).unwrap(),
            eviction_policy: EvictionPolicy::Clock,
            ..StoreConfig::default()
        });
        let target = Bytes::from_static(b"a");
        let other = Bytes::from_static(b"b");
        let now = Duration::ZERO;
        shard
            .set(target.clone(), Bytes::from_static(b"xx"), None, now)
            .unwrap();
        shard
            .set(other.clone(), Bytes::from_static(b"x"), None, now)
            .unwrap();

        assert!(matches!(
            shard.set(target.clone(), Bytes::from_static(b"xxx"), None, now),
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(shard.get(&target, now).unwrap().as_ref(), b"xx");
        assert!(shard.get(&other, now).is_some());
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

        assert!(shard.expire_at(
            &key,
            Duration::from_secs(5),
            replacement,
            ExpireCondition::Always
        ));
        assert_eq!(
            shard.ttl(&key, original),
            Ttl::Remaining(Duration::from_secs(10)),
        );

        assert!(!shard.expire_at(
            &key,
            replacement,
            Duration::from_secs(30),
            ExpireCondition::Always
        ));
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
        assert_eq!(after_purge.expired_entries, 1);
    }

    #[test]
    fn inline_set_defers_reclamation_without_changing_the_shard() {
        let mut shard = shard_with_limit(NonZeroU64::new(2).unwrap());
        let deadline = Duration::from_secs(1);
        shard
            .set(b"k", b"v", Some(deadline), Duration::ZERO)
            .unwrap();

        assert!(!shard.try_set_inline(b"n", b"v"));
        let stats = shard.stats();
        assert_eq!(stats.resident_entries, 1);
        assert_eq!(stats.charged_bytes, 2);
        assert_eq!(stats.rejected_writes, 0);
        assert_eq!(shard.next_deadline(), Some(deadline));

        shard.set(b"n", b"v", None, deadline).unwrap();
        assert_eq!(shard.stats().expired_entries, 1);
        assert!(shard.get(b"n", deadline).is_some());
    }

    #[test]
    fn reuse_defers_to_replacement_for_size_changes_expiry_and_budget_pressure() {
        let mut shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        shard.set(b"k", b"aa", None, Duration::ZERO).unwrap();
        assert!(!shard.try_reuse_value(b"k", b"zzz"));
        shard.set(b"x", b"zz", None, Duration::ZERO).unwrap();
        assert!(!shard.try_reuse_value(b"k", b"bb"));
        assert!(shard.del(b"x", Duration::ZERO));
        let ptr = shard.get(b"k", Duration::ZERO).unwrap().as_ref().as_ptr();
        assert!(shard.try_reuse_value(b"k", b"bb"));
        let held = shard.get(b"k", Duration::ZERO).unwrap();
        assert_eq!(held.as_ref().as_ptr(), ptr);
        assert!(!shard.try_reuse_value(b"k", b"dd"));
        drop(held);
        assert_eq!(shard.stats().charged_bytes, 3);
        let deadline = Duration::from_secs(1);
        shard
            .set(b"k", b"cc", Some(deadline), Duration::ZERO)
            .unwrap();
        assert!(!shard.try_reuse_value(b"k", b"dd"));
        assert_eq!(shard.ttl(b"k", deadline), Ttl::Missing);
    }

    #[test]
    fn prepared_value_remains_owned_until_the_shard_admits_it() {
        let mut shard = shard_with_limit(NonZeroU64::new(2).unwrap());
        let deadline = Duration::from_secs(1);
        shard
            .set(b"k", b"v", Some(deadline), Duration::ZERO)
            .unwrap();
        let mut prepared = Box::<[u8]>::from([0xff]);
        let original = prepared.as_ptr();

        assert!(matches!(
            shard.set_prepared(b"n", &mut prepared, None),
            Err(StoreError::MemoryLimitReached)
        ));
        assert_eq!(prepared.as_ptr(), original);
        assert_eq!(shard.stats().rejected_writes, 0);

        shard
            .set_prepared(b"n", &mut prepared, Some(deadline))
            .unwrap();
        assert!(prepared.is_empty());
        let lease = shard.get(b"n", deadline).unwrap();
        assert_eq!(lease.as_ref().as_ptr(), original);
        assert_eq!(lease.as_ref(), &[0xff]);
    }

    #[test]
    fn idle_worker_releases_the_charged_key_and_value() {
        use crate::shard::{ShardCommand, shard_worker::run_shard_loop};
        use crossfire::{mpsc, spsc};
        use std::{
            sync::{Arc, RwLock, atomic::Ordering},
            thread,
            time::Instant,
        };

        let shard = shard_with_limit(NonZeroU64::new(6).unwrap());
        let returned = shard.budget.returned();
        let (sender, inbox) = mpsc::bounded_blocking(1);
        let worker = thread::spawn(move || {
            run_shard_loop(inbox, Arc::new(RwLock::new(shard)), Instant::now());
        });
        let (reply, completion) = spsc::bounded_blocking(1);
        let timeout = Duration::from_secs(2);

        assert!(
            sender
                .send_timeout(
                    ShardCommand::Set {
                        input: crate::store::SetInput::Parts {
                            key: Bytes::from_static(b"k"),
                            value: Bytes::from_static(b"hello"),
                        },
                        options: SetOptions {
                            expiry: SetExpiry::Relative(Duration::from_millis(20)),
                            ..SetOptions::default()
                        },
                        reply,
                    }
                    .into(),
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
