use bytes::Bytes;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Owns a compact payload and credits its shard when the final handle drops.
pub(crate) struct ChargedBacking {
    /// Payload whose length matches the reserved backing bytes.
    buffer: Box<[u8]>,

    /// Shard counter that receives credit once this buffer has been freed.
    returned_bytes: Arc<AtomicU64>,
}

impl ChargedBacking {
    /// Copies a payload into shared immutable backing after the caller reserves its length.
    ///
    /// An empty payload needs no allocation or return credit.
    pub(crate) fn copy_from_slice(payload: &[u8], returned_bytes: Arc<AtomicU64>) -> Bytes {
        if payload.is_empty() {
            return Bytes::new();
        }

        Bytes::from_owner(Self {
            buffer: Box::from(payload),
            returned_bytes,
        })
    }
}

impl AsRef<[u8]> for ChargedBacking {
    fn as_ref(&self) -> &[u8] {
        &self.buffer
    }
}

impl Drop for ChargedBacking {
    fn drop(&mut self) {
        let bytes = self.buffer.len() as u64;
        drop(mem::take(&mut self.buffer));
        self.returned_bytes.fetch_add(bytes, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Entry;

    #[test]
    fn backing_returns_its_bytes_only_after_the_last_lease_drops() {
        let returned = Arc::new(AtomicU64::new(0));
        let entry = Entry::new(ChargedBacking::copy_from_slice(
            b"hello",
            Arc::clone(&returned),
        ));

        let first = entry.lease();
        let second = entry.lease();

        drop(entry);
        drop(first);
        assert_eq!(returned.load(Ordering::Relaxed), 0);
        assert_eq!(second.as_ref(), b"hello");

        drop(second);
        assert_eq!(returned.load(Ordering::Relaxed), 5);
    }
}
