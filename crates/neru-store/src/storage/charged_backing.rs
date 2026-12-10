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
    pub(super) fn overwrite(&mut self, value: &[u8]) {
        self.buffer.copy_from_slice(value);
    }

    pub(super) fn new(payload: &[u8], returned_bytes: Arc<AtomicU64>) -> Self {
        Self::from_box(Box::from(payload), returned_bytes)
    }

    pub(super) fn from_box(buffer: Box<[u8]>, returned_bytes: Arc<AtomicU64>) -> Self {
        Self {
            buffer,
            returned_bytes,
        }
    }

    /// Copies a key into shared immutable backing after the caller reserves its length.
    ///
    /// An empty payload needs no allocation or return credit.
    pub(crate) fn copy_key(payload: &[u8], returned_bytes: Arc<AtomicU64>) -> Bytes {
        if payload.is_empty() {
            return Bytes::new();
        }

        if payload.len() <= InlineKey::CAPACITY {
            let mut buffer = [0; InlineKey::CAPACITY];
            buffer[..payload.len()].copy_from_slice(payload);
            return Bytes::from_owner(InlineKey {
                buffer,
                len: payload.len(),
                returned_bytes,
            });
        }

        Bytes::from_owner(Self::new(payload, returned_bytes))
    }
}

/// Keeps a short key inside its shared owner, avoiding a separate payload allocation.
struct InlineKey {
    buffer: [u8; Self::CAPACITY],
    len: usize,
    returned_bytes: Arc<AtomicU64>,
}

impl InlineKey {
    const CAPACITY: usize = 16;
}

impl AsRef<[u8]> for InlineKey {
    fn as_ref(&self) -> &[u8] {
        &self.buffer[..self.len]
    }
}

impl Drop for InlineKey {
    fn drop(&mut self) {
        self.returned_bytes
            .fetch_add(self.len as u64, Ordering::Relaxed);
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
    fn key_backing_credits_its_length_on_last_drop() {
        let data = [0xff; InlineKey::CAPACITY + 1];
        for len in [0, InlineKey::CAPACITY, data.len()] {
            let returned = Arc::new(AtomicU64::new(0));
            let key = ChargedBacking::copy_key(&data[..len], returned.clone());
            let indexed_key = key.clone();
            drop(key);
            assert_eq!(returned.load(Ordering::Relaxed), 0);
            assert_eq!(indexed_key.as_ref(), &data[..len]);
            drop(indexed_key);
            assert_eq!(returned.load(Ordering::Relaxed), len as u64);
        }
    }

    #[test]
    fn backing_returns_its_bytes_only_after_the_last_lease_drops() {
        let returned = Arc::new(AtomicU64::new(0));
        let entry = Entry::copy_charged(b"hello", Arc::clone(&returned), None);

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
