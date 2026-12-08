use crate::entry::StoredEntry;
use crate::{Entry, StoreError, Ttl};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, RwLockWriteGuard};

/// A shard is where the key-value pairs lives.
///
/// It also tracks the amount of data stored through a synchronized [AtomicU64], reads and writes
/// are lock-optimized given the constraints so that a shard stays locked for the minimum possible
/// amount of cycles.
pub struct Shard {
    /// Entries by key, protected by a lock that allows concurrent readers.
    inner: RwLock<HashMap<Box<[u8]>, StoredEntry>>,

    /// Key and value bytes stored in this shard, readable without locking the entries.
    storage_usage: AtomicU64,
}

impl Shard {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(HashMap::new()),
            storage_usage: AtomicU64::new(0),
        }
    }

    /// Inserts or replaces an entry while enforcing the store-wide key and value byte limit.
    ///
    /// Returns [`StoreError::MemoryLimitReached`] if the reservation would exceed the limit.
    pub fn set_with_limit(
        &self,
        key: &[u8],
        stored_entry: StoredEntry,
        total_usage: &AtomicU64,
        limit: u64,
    ) -> Result<(), StoreError> {
        let value_len = stored_entry.entry().value().len() as u64;
        let mut entries = self.write_entries();

        let existing = entries.get_mut(key);
        let old_len = existing
            .as_ref()
            .map_or(0, |existing| existing.entry().value().len() as u64);

        let new_len = if existing.is_none() {
            value_len
                .checked_add(key.len() as u64)
                .ok_or(StoreError::MemoryLimitReached)?
        } else {
            value_len
        };
        let grown = new_len.saturating_sub(old_len);
        let freed = old_len.saturating_sub(new_len);

        if grown > 0 {
            total_usage
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |used| {
                    used.checked_add(grown).filter(|&next| next <= limit)
                })
                .map_err(|_| StoreError::MemoryLimitReached)?;
        }

        if let Some(existing) = existing {
            *existing = stored_entry;
        } else {
            entries.insert(key.into(), stored_entry);
        }

        if grown > 0 {
            self.storage_usage.fetch_add(grown, Ordering::Relaxed);
        } else {
            self.storage_usage.fetch_sub(freed, Ordering::Relaxed);
            total_usage.fetch_sub(freed, Ordering::Relaxed);
        }

        Ok(())
    }

    /// Removes the entry and releases its byte budget, returning whether it was live.
    pub fn del(&self, key: &[u8], total_usage: &AtomicU64) -> bool {
        let mut entries = self.write_entries();
        let Some((stored_key, stored_entry)) = entries.remove_entry(key) else {
            return false;
        };

        let entry = stored_entry.entry();
        let expires_at = entry.expires_at();
        let was_live =
            expires_at == 0 || (chrono::Utc::now().timestamp_millis().max(0) as u64) < expires_at;
        let freed = stored_key.len() as u64 + entry.value().len() as u64;
        if freed != 0 {
            self.storage_usage.fetch_sub(freed, Ordering::Relaxed);
            total_usage.fetch_sub(freed, Ordering::Relaxed);
        }

        // Release the lock before dropping the owned key and value.
        drop(entries);

        was_live
    }

    pub fn expire_at(&self, key: &[u8], expires_at: u64) -> bool {
        let mut entries = self.write_entries();
        let Some(entry) = entries.get_mut(key) else {
            return false;
        };
        let previous = entry.entry().expires_at();
        if previous != 0 && (chrono::Utc::now().timestamp_millis().max(0) as u64) >= previous {
            return false;
        }

        entry.set_expiration(expires_at);
        true
    }

    pub fn ttl(&self, key: &[u8]) -> Ttl {
        let entries = self.inner.read().unwrap_or_else(|err| err.into_inner());
        let Some(entry) = entries.get(key) else {
            return Ttl::Missing;
        };
        let expires_at = entry.entry().expires_at();
        if expires_at == 0 {
            return Ttl::Persistent;
        }

        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
        if expires_at <= now_ms {
            Ttl::Missing
        } else {
            Ttl::RemainingMillis(expires_at - now_ms)
        }
    }

    /// Retrieves a live [Entry] and updates its last-used timestamp.
    pub fn get(&self, key: &[u8]) -> Option<Entry> {
        let entries = self.inner.read().unwrap_or_else(|err| err.into_inner());
        let stored_entry = entries.get(key)?;
        let entry = stored_entry.entry();
        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;
        let expires_at = entry.expires_at();

        if expires_at != 0 && now_ms >= expires_at {
            return None;
        }

        stored_entry.touch(now_ms);

        Some(entry.clone())
    }

    /// Retrieves the amount in bytes of the data stored in this shard.
    pub fn storage_usage(&self) -> u64 {
        self.storage_usage.load(Ordering::Relaxed)
    }

    fn write_entries(&self) -> RwLockWriteGuard<'_, HashMap<Box<[u8]>, StoredEntry>> {
        self.inner.write().unwrap_or_else(|err| {
            let entries = err.into_inner();
            let usage = entries
                .iter()
                .map(|(key, stored_entry)| {
                    key.len() as u64 + stored_entry.entry().value().len() as u64
                })
                .sum();

            self.storage_usage.store(usage, Ordering::Relaxed);
            self.inner.clear_poison();

            entries
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;
    use std::thread;

    #[test]
    fn oversized_key_is_rejected_even_with_an_empty_value() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);
        let entry = StoredEntry::new(Entry::new([], 0), 1);

        assert!(matches!(
            shard.set_with_limit(b"large", entry, &total_usage, 4),
            Err(StoreError::MemoryLimitReached)
        ));
        assert!(shard.get(b"large").is_none());
        assert_eq!(shard.storage_usage(), 0);
        assert_eq!(total_usage.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn inserts_count_bytes_in_the_shard_and_store() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);

        for (key, len) in [("a", 4), ("b", 4), ("c", 2), ("d", 7), ("e", 1)] {
            let entry = StoredEntry::new(Entry::new(vec![0u8; len], 0), 1);
            shard
                .set_with_limit(key.as_bytes(), entry, &total_usage, 23)
                .unwrap();
        }

        assert_eq!(shard.storage_usage(), 23);
        assert_eq!(total_usage.load(Ordering::Relaxed), 23);
    }

    #[test]
    fn replacing_a_value_counts_only_the_size_difference() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);

        for len in [4, 5, 5, 2] {
            let entry = StoredEntry::new(Entry::new(vec![0u8; len], 0), 1);
            shard.set_with_limit(b"a", entry, &total_usage, 6).unwrap();

            assert_eq!(shard.storage_usage(), 1 + len as u64);
            assert_eq!(total_usage.load(Ordering::Relaxed), 1 + len as u64);
        }
    }

    #[test]
    fn replacing_an_entry_updates_its_value_and_expiration() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);
        let original = StoredEntry::new(Entry::new([0u8; 32], 8), 1);
        let replacement = StoredEntry::new(Entry::new([1u8; 8], 0), 2);

        shard
            .set_with_limit(b"a", original, &total_usage, 33)
            .unwrap();
        shard
            .set_with_limit(b"a", replacement, &total_usage, 33)
            .unwrap();

        let entry = shard.get(b"a").unwrap();
        assert_eq!(**entry.value(), [1u8; 8]);
        assert_eq!(entry.expires_at(), 0);
    }

    #[test]
    fn rejected_replacement_preserves_entry_and_usage() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);
        let original = StoredEntry::new(Entry::new([0u8; 4], u64::MAX), 1);
        let replacement = StoredEntry::new(Entry::new([1u8; 5], 0), 2);

        shard
            .set_with_limit(b"a", original, &total_usage, 5)
            .unwrap();
        assert!(matches!(
            shard.set_with_limit(b"a", replacement, &total_usage, 5),
            Err(StoreError::MemoryLimitReached)
        ));

        let entry = shard.get(b"a").unwrap();
        assert_eq!(**entry.value(), [0u8; 4]);
        assert_eq!(entry.expires_at(), u64::MAX);
        assert_eq!(shard.storage_usage(), 5);
        assert_eq!(total_usage.load(Ordering::Relaxed), 5);
    }

    #[test]
    fn get_updates_last_used_for_a_live_entry() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);
        let entry = StoredEntry::new(Entry::new([0u8], 0), 0);
        shard
            .set_with_limit(b"live", entry, &total_usage, 5)
            .unwrap();

        assert!(shard.get(b"live").is_some());
        assert!(shard.inner.read().unwrap()[b"live".as_slice()].last_used() > 0);
    }

    #[test]
    fn get_skips_expired_entries_without_touching_or_removing_them() {
        let shard = Shard::new();
        let total_usage = AtomicU64::new(0);
        let entry = StoredEntry::new(Entry::new([0u8], 1), 0);
        shard
            .set_with_limit(b"expired", entry, &total_usage, 8)
            .unwrap();

        assert!(shard.get(b"expired").is_none());
        assert_eq!(
            shard.inner.read().unwrap()[b"expired".as_slice()].last_used(),
            0
        );
        assert_eq!(shard.storage_usage(), 8);
        assert_eq!(total_usage.load(Ordering::Relaxed), 8);
    }

    #[test]
    fn concurrent_writes_to_different_shards_share_the_limit() {
        let shards = [Shard::new(), Shard::new()];
        let total_usage = AtomicU64::new(0);
        let start = Barrier::new(shards.len());

        let results = thread::scope(|scope| {
            let writes = shards.each_ref().map(|shard| {
                scope.spawn(|| {
                    let entry = StoredEntry::new(Entry::new([0u8; 4], 0), 1);
                    start.wait();
                    shard.set_with_limit(b"a", entry, &total_usage, 9)
                })
            });
            writes.map(|write| write.join().unwrap())
        });

        assert!(matches!(
            results,
            [Ok(()), Err(StoreError::MemoryLimitReached)]
                | [Err(StoreError::MemoryLimitReached), Ok(())]
        ));
        assert_eq!(shards.iter().map(Shard::storage_usage).sum::<u64>(), 5);
        assert_eq!(total_usage.load(Ordering::Relaxed), 5);
    }
}
