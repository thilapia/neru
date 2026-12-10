use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Tracks the backing bytes reserved by one shard.
pub(super) struct ShardBudget {
    /// Maximum number of backing bytes the shard can reserve.
    limit: NonZeroU64,

    /// Reserved bytes before applying any pending return credits.
    charged: u64,

    /// Bytes freed since the owner last collected return credits.
    returned: Arc<AtomicU64>,
}

impl ShardBudget {
    /// Starts with an empty budget and no pending credits.
    pub(super) fn new(limit: NonZeroU64) -> Self {
        Self {
            limit,
            charged: 0,
            returned: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Reserves bytes for backing storage before it is allocated.
    pub(super) fn try_reserve(&mut self, bytes: u64) -> bool {
        self.collect_returns();

        let Some(next) = self.charged.checked_add(bytes) else {
            return false;
        };

        if next > self.limit.get() {
            return false;
        }

        self.charged = next;
        true
    }

    /// Applies pending credits and returns charged bytes followed by the byte limit.
    pub(super) fn usage(&mut self) -> (u64, u64) {
        self.collect_returns();
        (self.charged, self.limit.get())
    }

    /// Shares the credit counter with a backing allocation.
    pub(super) fn returned(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.returned)
    }

    /// Drains credits published by backing allocations after they were freed.
    fn collect_returns(&mut self) {
        if self.returned.load(Ordering::Relaxed) == 0 {
            return;
        }
        let returned = self.returned.swap(0, Ordering::Relaxed);
        self.charged = self
            .charged
            .checked_sub(returned)
            .expect("backing can only return bytes previously charged");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entry;

    #[test]
    fn reserved_bytes_are_reusable_only_after_the_final_lease_drops() {
        let mut budget = ShardBudget::new(NonZeroU64::new(5).unwrap());

        assert!(budget.try_reserve(5));
        let entry = Entry::copy_charged(b"hello", budget.returned(), None);
        let lease = entry.lease();
        drop(entry);

        assert!(!budget.try_reserve(1));
        assert_eq!(lease.as_ref(), b"hello");

        drop(lease);

        assert!(budget.try_reserve(5));
        assert!(!budget.try_reserve(1));
    }
}
