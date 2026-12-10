use bytes::{Buf, Bytes};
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

    /// A compact value prepared by a plain SET before taking the shard lock.
    Prepared { key: Bytes, value: Box<[u8]> },
}

impl SetInput {
    /// Borrows the binary key for routing or execution.
    pub(crate) fn key(&self) -> &[u8] {
        match self {
            Self::Parts { key, .. } | Self::Prepared { key, .. } => key,
            Self::Frame { frame, key, .. } => &frame[key.clone()],
        }
    }

    /// Borrows the binary value for storage admission.
    pub(crate) fn value(&self) -> &[u8] {
        match self {
            Self::Parts { value, .. } => value,
            Self::Frame { frame, value, .. } => &frame[value.clone()],
            Self::Prepared { value, .. } => value,
        }
    }

    pub(crate) fn prepare(self) -> Self {
        match self {
            Self::Parts { key, value } => Self::Prepared {
                key,
                value: Box::from(value.as_ref()),
            },
            Self::Frame {
                mut frame,
                key,
                value,
            } => {
                let value = Box::from(&frame[value]);
                frame.advance(key.start);
                frame.truncate(key.len());
                Self::Prepared { key: frame, value }
            }
            prepared @ Self::Prepared { .. } => prepared,
        }
    }

    /// Returns the logical bytes held by the incoming buffers.
    pub(crate) fn payload_bytes(&self) -> u64 {
        match self {
            Self::Parts { key, value } => (key.len() as u64).saturating_add(value.len() as u64),
            Self::Frame { frame, .. } => frame.len() as u64,
            Self::Prepared { key, value } => (key.len() as u64).saturating_add(value.len() as u64),
        }
    }
}
