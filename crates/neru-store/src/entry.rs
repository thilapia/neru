use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// An entry contains the data and metadata of what was saved into the key-value store.
#[derive(Clone)]
pub struct Entry {
    /// The value bytes itself wrapped in an Arc for cheaper cloning and avoiding references across
    /// thread boundaries.
    value: Arc<[u8]>,

    /// Unix millis timestamp with the precise moment this entry should expire.
    ///
    /// Any value greater than zero configures a time of expiration.
    ///
    /// This is taken into consideration when evicting entries either during automatic cleanup or
    /// forced eviction to free space for new entries.
    expires_at: u64,
}

impl Entry {
    pub fn new(value: impl Into<Arc<[u8]>>, expires_at: u64) -> Self {
        Self {
            value: value.into(),
            expires_at,
        }
    }

    pub fn value(&self) -> &Arc<[u8]> {
        &self.value
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }
}

/// Wrapper around an [Entry] used to add store-internal metadata and other controls.
pub(crate) struct StoredEntry {
    /// The inner entry that this wraps.
    entry: Entry,

    /// Unix timestamp (millis) of when this was last accessed which considers either updating or
    /// retrieving.
    last_used: AtomicU64,
}

impl StoredEntry {
    pub fn new(entry: Entry, timestamp: u64) -> Self {
        Self {
            entry,
            last_used: AtomicU64::new(timestamp),
        }
    }

    /// Update the last used stamp on this entry wrapper.
    ///
    /// It uses proper atomic operations to guarantee that ordering is kept.
    pub fn touch(&self, timestamp: u64) {
        self.last_used.fetch_max(timestamp, Ordering::Relaxed);
    }

    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    pub fn set_expiration(&mut self, expires_at: u64) {
        self.entry.expires_at = expires_at;
    }

    pub fn last_used(&self) -> u64 {
        self.last_used.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, StoredEntry};

    #[test]
    fn delayed_touch_preserves_newer_stamp() {
        let entry = StoredEntry::new(Entry::new([0u8], 0), 1);
        assert_eq!(entry.last_used(), 1);

        entry.touch(3);
        entry.touch(2);
        assert_eq!(entry.last_used(), 3);
    }
}
