use std::sync::Arc;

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
