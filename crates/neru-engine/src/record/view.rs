use crate::Meta;

/// A borrowed, immutable view of a record and its immediate metadata.
///
/// The payload references memory owned by the storage engine, and the view cannot outlive the
/// borrow from which it was obtained.
///
/// Copying this view does not copy the underlying payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordRef<'a> {
    /// Metadata captured from the observed version of the record.
    pub meta: Meta,

    /// The immutable payload of the observed record.
    pub value: &'a [u8],
}

impl AsRef<[u8]> for RecordRef<'_> {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Revision;
    use std::num::NonZeroU64;

    fn view(value: &[u8]) -> RecordRef<'_> {
        RecordRef {
            meta: Meta {
                revision: Revision {
                    lineage: 1,
                    partition: 0,
                    sequence: NonZeroU64::MIN,
                },
                deadline: None,
                len: value.len(),
            },
            value,
        }
    }

    #[test]
    fn record_view_borrows_the_original_payload() {
        let value = Vec::from(b"hello");

        let record = view(&value);

        assert_eq!(record.value.as_ptr(), value.as_ptr());
        assert_eq!(record.value.len(), value.len());
    }

    #[test]
    fn copying_a_view_preserves_the_payload_pointer() {
        let value = Vec::from(b"hello");

        let first = view(&value);
        let second = first;

        assert_eq!(first.value.as_ptr(), second.value.as_ptr());
        assert_eq!(first.meta, second.meta);
    }

    #[test]
    fn empty_payload_is_a_valid_record() {
        let record = view(&[]);

        assert!(record.value.is_empty());
        assert_eq!(record.meta.len, 0);
    }

    #[test]
    fn as_ref_exposes_the_original_payload() {
        let value = Vec::from(b"hello");

        let record = view(&value);

        let bytes: &[u8] = record.as_ref();

        assert_eq!(bytes.as_ptr(), value.as_ptr());
        assert_eq!(bytes, value.as_slice());
    }

    #[test]
    fn metadata_outlives_the_borrowed_payload() {
        let meta = {
            let value = Vec::from(b"hello");

            let record = view(&value);

            record.meta
        };

        assert_eq!(meta.len, 5);
        assert_eq!(meta.deadline, None);
    }
}
