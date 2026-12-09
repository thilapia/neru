use crate::{Entry, ReadLease};
use ahash::RandomState;
use bytes::Bytes;
use std::collections::HashMap;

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
    pub(crate) fn set(&mut self, key: Bytes, value: Bytes) {
        self.entries.insert(key, Entry::new(value));
    }

    /// Get a read lease for a value, if the key is present.
    pub(crate) fn get(&self, key: &[u8]) -> Option<ReadLease> {
        self.entries.get(key).map(Entry::lease)
    }

    /// Deletes an existing value associated with a key.
    pub(crate) fn del(&mut self, key: &[u8]) -> bool {
        self.entries.remove(key).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_a_binary_key_preserves_an_earlier_lease() {
        let mut shard = ShardCore::new();
        let key = b"\x00\xff";

        assert!(shard.get(key).is_none());

        shard.set(Bytes::from_static(key), Bytes::from_static(b"first"));
        let earlier = shard.get(key).unwrap();

        shard.set(Bytes::from_static(key), Bytes::from_static(b"second"));

        assert_eq!(shard.get(key).unwrap().as_ref(), b"second");
        assert_eq!(earlier.as_ref(), b"first");
    }
}
