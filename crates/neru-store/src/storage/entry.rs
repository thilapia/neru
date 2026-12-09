use super::ReadLease;
use bytes::Bytes;

/// The value currently stored for a key.
pub struct Entry {
    value: Bytes,
}

impl Entry {
    /// Takes the ownership of the value without copying, cloning, or moving the underlying buffer.
    pub fn new(value: Bytes) -> Self {
        Self { value }
    }

    /// Acquire a read-only owned view for the value.
    pub fn lease(&self) -> ReadLease {
        // This actually does not clone the underlying buffer, only the handle, just like an Arc.
        ReadLease::new(self.value.clone())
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
