use bytes::Bytes;
use std::ops::Range;

/// Incoming SET arguments, owned until the shard finishes the write.
pub(crate) enum SetInput {
    /// Arguments supplied as independent buffers by an embedding caller.
    Parts {
        /// Binary key.
        key: Bytes,

        /// Binary value.
        value: Bytes,
    },

    /// Arguments in a shared frame, with ranges checked before submission.
    Frame {
        /// Original frame bytes.
        frame: Bytes,

        /// Key range within the frame.
        key: Range<usize>,

        /// Value range within the frame.
        value: Range<usize>,
    },
}

impl SetInput {
    /// Borrows the binary key for routing or execution.
    pub(crate) fn key(&self) -> &[u8] {
        match self {
            Self::Parts { key, .. } => key,
            Self::Frame { frame, key, .. } => &frame[key.clone()],
        }
    }

    /// Borrows the binary value for storage admission.
    pub(crate) fn value(&self) -> &[u8] {
        match self {
            Self::Parts { value, .. } => value,
            Self::Frame { frame, value, .. } => &frame[value.clone()],
        }
    }

    /// Returns the logical bytes held by the incoming buffers.
    pub(crate) fn payload_bytes(&self) -> u64 {
        match self {
            Self::Parts { key, value } => (key.len() as u64).saturating_add(value.len() as u64),
            Self::Frame { frame, .. } => frame.len() as u64,
        }
    }
}
