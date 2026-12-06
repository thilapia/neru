use crate::Entry;
use crate::entry::StoredEntry;
use std::collections::HashMap;
use std::sync::atomic::AtomicU64;
use std::sync::{RwLock, atomic};

/// A shard is where the key-value pairs lives.
///
/// It also tracks the amount of data stored through a synchronized [AtomicU64], reads and writes
/// are lock-optimized given the constraints so that a shard stays locked for the minimum possible
/// amount of cycles.
pub struct Shard {
    inner: RwLock<HashMap<String, StoredEntry>>,
    storage_usage: AtomicU64,
}

impl Shard {
    pub fn new() -> Self {
        Self {
            inner: RwLock::new(HashMap::new()),
            storage_usage: AtomicU64::new(0),
        }
    }

    /// Set a new [Entry] associated with a specific key.
    ///
    /// This function effectively replaces any existing entry data.
    pub fn set(&self, key: impl Into<String>, stored_entry: StoredEntry) {
        let key = key.into();
        let entry_value_len = stored_entry.entry().value().len() as u64;

        let mut entries = self.inner.write().unwrap_or_else(|err| {
            let entries = err.into_inner();
            let usage = entries
                .values()
                .map(|stored_entry| stored_entry.entry().value().len() as u64)
                .sum();

            self.storage_usage.store(usage, atomic::Ordering::Relaxed);
            self.inner.clear_poison();

            entries
        });
        let old_entry = entries.insert(key, stored_entry);
        let old_entry_len = old_entry
            .map(|stored_entry| stored_entry.entry().value().len() as u64)
            .unwrap_or(0);

        if entry_value_len >= old_entry_len {
            self.storage_usage
                .fetch_add(entry_value_len - old_entry_len, atomic::Ordering::Relaxed);
        } else {
            self.storage_usage
                .fetch_sub(old_entry_len - entry_value_len, atomic::Ordering::Relaxed);
        }
    }

    /// Retrieves an existing [Entry] in the shard.
    ///
    /// In case that the entry does not exist, [None] is returned.
    pub fn get(&self, key: &str) -> Option<Entry> {
        let entries = self.inner.read().unwrap_or_else(|err| err.into_inner());
        entries
            .get(key)
            .map(|stored_entry| stored_entry.entry().clone())
    }

    /// Retrieves the amount in bytes of the data stored in this shard.
    pub fn storage_usage(&self) -> u64 {
        self.storage_usage.load(atomic::Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_subsequential_sets_must_have_correct_storage_usage() {
        let shard = Shard::new();

        shard.set("a", StoredEntry::new(Entry::new([0; 4], 0), 1));
        shard.set("b", StoredEntry::new(Entry::new([1; 4], 0), 2));
        shard.set("c", StoredEntry::new(Entry::new([2; 2], 0), 3));
        shard.set("d", StoredEntry::new(Entry::new([3; 7], 0), 4));
        shard.set("e", StoredEntry::new(Entry::new([4; 1], 0), 5));

        assert_eq!(
            shard.storage_usage(),
            18,
            "memory usage accounting does not match"
        );
    }

    #[test]
    fn with_same_key_storage_usage_must_be_updated() {
        let shard = Shard::new();
        shard.set("a", StoredEntry::new(Entry::new([0; 4], 0), 1));
        shard.set("a", StoredEntry::new(Entry::new([1; 5], 0), 2));
        assert_eq!(
            shard.storage_usage(),
            5,
            "storage usage accounting does not match"
        );

        let shard = Shard::new();
        shard.set("b", StoredEntry::new(Entry::new([0; 4], 0), 1));
        shard.set("b", StoredEntry::new(Entry::new([1; 2], 0), 2));
        assert_eq!(
            shard.storage_usage(),
            2,
            "storage usage accounting does not match"
        );
    }

    #[test]
    fn with_same_key_value_must_be_replaced() {
        let shard = Shard::new();
        let original_value = [0u8; 32];
        let new_value = [1u8; 8];

        shard.set("a", StoredEntry::new(Entry::new(original_value, 8), 1));
        shard.set("a", StoredEntry::new(Entry::new(new_value, 0), 2));

        let entry = shard.get("a").unwrap();
        assert_eq!(
            **entry.value(),
            new_value,
            "data layout does not match the new value"
        );
        assert_eq!(entry.expires_at(), 0, "ttl does not match the new entry");
    }
}
