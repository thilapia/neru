use super::ReadLease;
use crate::storage::Ttl;
use bytes::Bytes;
use std::time::Duration;

/// The value currently stored for a key.
pub struct Entry {
    /// Immutable value handle shared with read leases.
    value: Bytes,

    /// Deadline on the owning shard's elapsed clock, or no expiration.
    expires_at: Option<Duration>,
}

impl Entry {
    /// Takes the ownership of the value without copying, cloning, or moving the underlying buffer.
    pub fn new(value: Bytes) -> Self {
        Self::with_deadline(value, None)
    }

    /// Acquire a read-only owned view for the value.
    pub fn lease(&self) -> ReadLease {
        // This actually does not clone the underlying buffer, only the handle, just like an Arc.
        ReadLease::new(self.value.clone())
    }

    /// Takes the ownership of the value without copying, cloning, or moving the underlying buffer
    /// and sets a deadline (TTL).
    pub(crate) fn with_deadline(value: Bytes, expires_at: Option<Duration>) -> Self {
        Self { value, expires_at }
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
