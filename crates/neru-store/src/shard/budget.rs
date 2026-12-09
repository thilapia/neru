use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub(super) struct ShardBudget {
    limit: NonZeroU64,
    charged: u64,
    returned: Arc<AtomicU64>,
}

impl ShardBudget {
    pub(super) fn new(limit: NonZeroU64) -> Self {
        Self {
            limit,
            charged: 0,
            returned: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Reserves bytes for backing storage before it is allocated.
    pub(super) fn try_reserve(&mut self, bytes: u64) -> bool {
        let returned = self.returned.swap(0, Ordering::Relaxed);
        self.charged = self
            .charged
            .checked_sub(returned)
            .expect("backing can only return bytes previously charged");

        let Some(next) = self.charged.checked_add(bytes) else {
            return false;
        };

        if next > self.limit.get() {
            return false;
        }

        self.charged = next;
        true
    }

    pub(super) fn returned(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.returned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Entry, storage::ChargedBacking};

    #[test]
    fn reserved_bytes_are_reusable_only_after_the_final_lease_drops() {
        let mut budget = ShardBudget::new(NonZeroU64::new(5).unwrap());

        assert!(budget.try_reserve(5));
        let entry = Entry::new(ChargedBacking::copy_from_slice(b"hello", budget.returned()));
        let lease = entry.lease();
        drop(entry);

        assert!(!budget.try_reserve(1));
        assert_eq!(lease.as_ref(), b"hello");

        drop(lease);

        assert!(budget.try_reserve(5));
        assert!(!budget.try_reserve(1));
    }
}
