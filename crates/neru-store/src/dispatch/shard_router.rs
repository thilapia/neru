use ahash::RandomState;
use std::num::NonZeroUsize;

/// Routes a key operation to a specific shard.
pub(crate) struct ShardRouter {
    /// Fixed number of shard inboxes available for routing.
    shard_count: NonZeroUsize,

    /// Hash seed retained for the lifetime of this router.
    hasher: RandomState,
}

impl ShardRouter {
    /// Creates a router with a fresh hash seed and a fixed shard count.
    pub(crate) fn new(shard_count: NonZeroUsize) -> Self {
        Self {
            shard_count,
            hasher: RandomState::new(),
        }
    }

    /// Returns an index into the store's shard table.
    pub(crate) fn shard_index(&self, key: &[u8]) -> usize {
        let hash = self.hasher.hash_one(key);
        (hash % self.shard_count.get() as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_binary_keys_route_to_the_same_shard() {
        let count = NonZeroUsize::new(3).unwrap();
        let router = ShardRouter::new(count);
        let first = [0, 255, 42];
        let second = [0, 255, 42];

        let index = router.shard_index(&first);
        assert!(index < count.get());
        assert_eq!(index, router.shard_index(&second));
    }

    #[test]
    fn one_shard_receives_every_key() {
        let router = ShardRouter::new(NonZeroUsize::MIN);

        for key in [b"".as_slice(), b"hello", b"\x00\xff"] {
            assert_eq!(router.shard_index(key), 0);
        }
    }
}
