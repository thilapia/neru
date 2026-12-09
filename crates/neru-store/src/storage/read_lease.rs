use bytes::Bytes;

/// Keeps an immutable view of a value alive for a reader.
pub struct ReadLease {
    /// Shared handle to the immutable value backing.
    value: Bytes,
}

impl ReadLease {
    /// Takes ownership of a shared value handle.
    pub(super) fn new(value: Bytes) -> Self {
        Self { value }
    }
}

impl AsRef<[u8]> for ReadLease {
    fn as_ref(&self) -> &[u8] {
        self.value.as_ref()
    }
}
