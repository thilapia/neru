use super::{ChargedBacking, ReadLease};
use crate::storage::Ttl;
use bytes::Bytes;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

/// The value currently stored for a key.
pub struct Entry {
    /// Immutable value handle shared with read leases.
    value: Arc<ValueBacking>,

    /// Deadline on the owning shard's elapsed clock, or no expiration.
    expires_at: Option<Duration>,

    /// Index of the key in the owning shard's CLOCK ring, if enabled.
    pub(crate) clock_slot: Option<usize>,
}

pub(super) enum ValueBacking {
    External(Bytes),
    Charged(ChargedBacking),
}

impl AsRef<[u8]> for ValueBacking {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::External(value) => value.as_ref(),
            Self::Charged(value) => value.as_ref(),
        }
    }
}

impl Entry {
    /// Takes the ownership of the value without copying, cloning, or moving the underlying buffer.
    pub fn new(value: Bytes) -> Self {
        Self::with_deadline(ValueBacking::External(value), None)
    }

    /// Acquire a read-only owned view for the value.
    pub fn lease(&self) -> ReadLease {
        ReadLease::new(Arc::clone(&self.value))
    }

    /// Reports whether any read lease shares this entry's value handle.
    pub(crate) fn has_outstanding_leases(&self) -> bool {
        Arc::strong_count(&self.value) > 1
    }

    /// Leaves leased values and entries tracked by the expiration index on the replacement path.
    pub(crate) fn try_overwrite(&mut self, value: &[u8]) -> bool {
        if self.expires_at.is_some() || self.value_len() != value.len() {
            return false;
        }
        if let Some(ValueBacking::Charged(backing)) = Arc::get_mut(&mut self.value) {
            backing.overwrite(value);
            return true;
        }
        false
    }

    /// Copies a reserved payload into the backing shared directly with read leases.
    pub(crate) fn copy_charged(
        value: &[u8],
        returned_bytes: Arc<AtomicU64>,
        expires_at: Option<Duration>,
    ) -> Self {
        Self::own_charged(Box::from(value), returned_bytes, expires_at)
    }

    pub(crate) fn own_charged(
        value: Box<[u8]>,
        returned_bytes: Arc<AtomicU64>,
        expires_at: Option<Duration>,
    ) -> Self {
        let value = if value.is_empty() {
            ValueBacking::External(Bytes::new())
        } else {
            ValueBacking::Charged(ChargedBacking::from_box(value, returned_bytes))
        };
        Self::with_deadline(value, expires_at)
    }

    fn with_deadline(value: ValueBacking, expires_at: Option<Duration>) -> Self {
        Self {
            value: Arc::new(value),
            expires_at,
            clock_slot: None,
        }
    }

    /// Returns the size of the immutable value payload.
    pub(crate) fn value_len(&self) -> usize {
        self.value.as_ref().as_ref().len()
    }

    /// Validate if an entry is alive at a certain moment in time.
    pub(crate) fn is_live_at(&self, now: Duration) -> bool {
        self.ttl_at(now) != Ttl::Missing
    }

    /// Get the TTL status at a given time for this entry.
    pub(crate) fn ttl_at(&self, now: Duration) -> Ttl {
        match self.expires_at {
            None => Ttl::Persistent,
            Some(deadline) if now < deadline => Ttl::Remaining(deadline - now),
            Some(_) => Ttl::Missing,
        }
    }

    /// Set a new TTL associated with the entry.
    pub(crate) fn set_deadline(&mut self, deadline: Duration) {
        self.expires_at = Some(deadline);
    }

    /// Get the current TTL associated with the entry.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.expires_at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_tracks_outstanding_leases_until_the_last_one_drops() {
        let entry = Entry::new(Bytes::from_static(b"value"));
        assert!(!entry.has_outstanding_leases());

        let first = entry.lease();
        let second = entry.lease();
        assert!(entry.has_outstanding_leases());

        drop(first);
        assert!(entry.has_outstanding_leases());

        drop(second);
        assert!(!entry.has_outstanding_leases());
    }

    #[test]
    fn lease_keeps_the_original_buffer_alive_after_entry_is_dropped() {
        let value = Bytes::from(vec![0, 255, 42]);
        let original_ptr = value.as_ptr();

        let entry = Entry::new(value);
        let lease = entry.lease();
        drop(entry);

        assert_eq!(lease.as_ref(), &[0, 255, 42]);
        assert_eq!(lease.as_ref().as_ptr(), original_ptr);
    }
}
