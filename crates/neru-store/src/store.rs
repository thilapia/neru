use crate::entry::StoredEntry;
use crate::shard::Shard;
use crate::{Entry, StoreError};
use std::hash::{BuildHasher, RandomState};
use std::num::{NonZeroU64, NonZeroUsize};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// The remaining lifetime of a key at the time of a lookup.
#[derive(Debug, PartialEq, Eq)]
pub enum Ttl {
    Missing,
    Persistent,
    RemainingMillis(u64),
}

/// An in-memory key-value store with expiring entries and a shared key and value byte limit.
///
/// Keys are routed to shards so reads and writes on different shards can proceed concurrently.
pub struct Store {
    /// Maximum number of key and value bytes across all shards.
    maximum_memory_limit: NonZeroU64,

    /// Total key and value bytes accounted for, including reservations for pending writes.
    total_memory_usage: AtomicU64,

    /// Shards indexed by the key's hash.
    shards: Arc<[Shard]>,

    /// Hash state shared by all lookups and writes in this store.
    shard_hasher: RandomState,
}

impl Store {
    pub fn new(shards_count: NonZeroUsize, maximum_memory_limit: NonZeroU64) -> Arc<Self> {
        let shards: Arc<[Shard]> = (0..shards_count.get()).map(|_| Shard::new()).collect();
        let shard_hasher = RandomState::new();

        Arc::new(Self {
            maximum_memory_limit,
            total_memory_usage: AtomicU64::new(0),
            shards,
            shard_hasher,
        })
    }

    /// Stores an entry for the given byte key, replacing any existing entry.
    ///
    /// Returns [`StoreError::MemoryLimitReached`] if the write exceeds the store's key and value byte
    /// limit.
    pub fn set(&self, key: impl AsRef<[u8]>, entry: Entry) -> Result<(), StoreError> {
        let key = key.as_ref();
        let now_ms = chrono::Utc::now().timestamp_millis().max(0) as u64;

        let stored_entry = StoredEntry::new(entry, now_ms);

        self.shard_for_key(key).set_with_limit(
            key,
            stored_entry,
            &self.total_memory_usage,
            self.maximum_memory_limit.get(),
        )
    }

    /// Returns the entry for `key` and marks it as accessed.
    ///
    /// Returns `None` if the key is missing or the entry has expired.
    pub fn get(&self, key: impl AsRef<[u8]>) -> Option<Entry> {
        let key = key.as_ref();
        self.shard_for_key(key).get(key)
    }

    /// Removes a key and releases its bytes from the store budget.
    ///
    /// Returns `true` if the key was live. Missing and expired keys return `false`.
    pub fn del(&self, key: impl AsRef<[u8]>) -> bool {
        let key = key.as_ref();
        self.shard_for_key(key).del(key, &self.total_memory_usage)
    }

    /// Updates the Unix-millisecond deadline of a live key.
    ///
    /// Returns false for a missing or expired key.
    pub fn expire_at(&self, key: impl AsRef<[u8]>, expires_at: NonZeroU64) -> bool {
        let key = key.as_ref();
        self.shard_for_key(key).expire_at(key, expires_at.get())
    }

    /// Reads the remaining lifetime without marking the key as accessed.
    pub fn ttl(&self, key: impl AsRef<[u8]>) -> Ttl {
        let key = key.as_ref();
        self.shard_for_key(key).ttl(key)
    }

    /// Finds the exact [Shard] for the given key.
    fn shard_for_key(&self, key: &[u8]) -> &Shard {
        let hash = self.shard_hasher.hash_one(key);
        let index = (hash % self.shards.len() as u64) as usize;
        &self.shards[index]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroUsize;

    #[test]
    fn byte_keys_preserve_raw_bytes_and_allow_empty_keys() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(7).unwrap());
        let key = [0, 255];
        store.set(key, Entry::new([1u8], 0)).unwrap();
        store.set(b"", Entry::new([2u8], 0)).unwrap();
        store.set(vec![0u8, 254], Entry::new([3u8], 0)).unwrap();
        store.set(key, Entry::new([4u8], 0)).unwrap();

        assert_eq!(**store.get(key).unwrap().value(), [4]);
        assert_eq!(**store.get("").unwrap().value(), [2]);
        assert_eq!(**store.get([0, 254]).unwrap().value(), [3]);
        assert!(store.get([255]).is_none());
    }

    #[test]
    fn del_reclaims_live_and_expired_bytes_and_keeps_held_reads_valid() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(7).unwrap());
        store.set([0, 255], Entry::new([1u8; 2], 0)).unwrap();
        store.set("old", Entry::new([], 1)).unwrap();
        let held_entry = store.get([0, 255]).unwrap();

        assert!(store.del([0, 255]));
        assert!(!store.del([0, 255]));
        assert!(!store.del("old"));
        assert!(store.get([0, 255]).is_none());
        assert_eq!(**held_entry.value(), [1, 1]);
        assert!(store.shards.iter().all(|shard| shard.storage_usage() == 0));
        store.set("new", Entry::new([2u8; 4], 0)).unwrap();
    }

    #[test]
    fn get_returns_only_live_entries() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(13).unwrap());
        store.set("live", Entry::new([1u8], 0)).unwrap();
        store.set("expired", Entry::new([2u8], 1)).unwrap();

        assert_eq!(**store.get("live").unwrap().value(), [1u8]);
        assert!(store.get("missing").is_none());
        assert!(store.get("expired").is_none());
    }

    #[test]
    fn replacing_an_expired_entry_makes_the_key_readable_again() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(5).unwrap());
        store.set("key", Entry::new([1u8], 1)).unwrap();
        assert!(store.get("key").is_none());

        store.set("key", Entry::new([2u8, 3], 0)).unwrap();

        let entry = store.get("key").unwrap();
        assert_eq!(**entry.value(), [2u8, 3]);
        assert_eq!(entry.expires_at(), 0);
    }

    #[test]
    fn keys_on_different_shards_share_the_store_limit() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(18).unwrap());
        let first_key = "first";
        let first_shard = store.shard_for_key(first_key.as_bytes());
        let second_key = (0..128)
            .map(|index| format!("other-{index:03}"))
            .find(|key| !std::ptr::eq(first_shard, store.shard_for_key(key.as_bytes())))
            .expect("expected a key on the other shard");

        store.set(first_key, Entry::new([1u8; 4], 0)).unwrap();
        assert!(matches!(
            store.set(second_key.as_str(), Entry::new([2u8], 0)),
            Err(StoreError::MemoryLimitReached)
        ));
        assert!(store.get(&second_key).is_none());
        assert_eq!(**store.get(first_key).unwrap().value(), [1u8; 4]);

        store.set(first_key, Entry::new([1u8; 3], 0)).unwrap();
        store
            .set(second_key.as_str(), Entry::new([2u8], 0))
            .unwrap();
        assert_eq!(**store.get(first_key).unwrap().value(), [1u8; 3]);
        assert_eq!(**store.get(&second_key).unwrap().value(), [2u8]);
    }

    #[test]
    fn rejected_replacement_preserves_the_previous_entry() {
        let store = Store::new(NonZeroUsize::new(2).unwrap(), NonZeroU64::new(5).unwrap());
        store.set("key", Entry::new([1u8], u64::MAX)).unwrap();
        assert!(matches!(
            store.set("key", Entry::new([2u8; 3], 0)),
            Err(StoreError::MemoryLimitReached)
        ));

        let entry = store.get("key").unwrap();
        assert_eq!(**entry.value(), [1u8]);
        assert_eq!(entry.expires_at(), u64::MAX);

        store
            .set("", Entry::new([3u8], 0))
            .expect("the rejected replacement should leave one byte available");
    }
}
