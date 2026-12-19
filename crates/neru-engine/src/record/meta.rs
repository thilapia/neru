//! The metadata of an entry helps aggregate certain information that can be retrieved more easily
//! and cheaply rather than retrieving the whole multi-MiB record.

use crate::Revision;
use std::time::{Duration, Instant};

/// Metadata associated with an observed version of a record.
///
/// The metadata describes the record at the instant it was observed, subsequent mutations do not
/// update previously returned metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    /// Identifies the observed version of the record.
    pub revision: Revision,

    /// The monotonic instant at which the record becomes logically absent.
    ///
    /// A value of `None` represents a record without expiration.
    pub deadline: Option<Instant>,

    /// Length of the record payload in bytes.
    pub len: usize,
}

impl Meta {
    /// Returns whether the record has reached its expiration deadline.
    #[inline]
    pub fn is_expired_at(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }

    /// Returns the remaining lifetime of the record at the given instant.
    ///
    /// Returns `None` for records without expiration and `Some(Duration::ZERO)` for expired
    /// records.
    #[inline]
    pub fn remaining_at(&self, now: Instant) -> Option<Duration> {
        self.deadline
            .map(|deadline| deadline.saturating_duration_since(now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;

    fn metadata(deadline: Option<Instant>) -> Meta {
        Meta {
            revision: Revision {
                lineage: 1,
                partition: 0,
                sequence: NonZeroU64::MIN,
            },
            deadline,
            len: 128,
        }
    }

    #[test]
    fn persistent_records_have_no_expiration() {
        let now = Instant::now();
        let meta = metadata(None);

        assert!(!meta.is_expired_at(now));
        assert_eq!(meta.remaining_at(now), None);
    }

    #[test]
    fn remaining_lifetime_is_derived_from_the_deadline() {
        let now = Instant::now();

        let deadline = now + Duration::from_secs(60);
        let meta = metadata(Some(deadline));

        let later = now + Duration::from_secs(15);

        assert_eq!(meta.remaining_at(later), Some(Duration::from_secs(45)));
        assert!(!meta.is_expired_at(later));
    }

    #[test]
    fn record_expires_at_its_exact_deadline() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(1);

        let meta = metadata(Some(deadline));

        let before = deadline - Duration::from_nanos(1);
        let after = deadline + Duration::from_nanos(1);

        assert!(!meta.is_expired_at(before));
        assert!(meta.is_expired_at(deadline));
        assert!(meta.is_expired_at(after));
    }

    #[test]
    fn expired_records_have_zero_remaining_lifetime() {
        let now = Instant::now();

        let deadline = now + Duration::from_secs(1);
        let meta = metadata(Some(deadline));

        let later = now + Duration::from_secs(10);

        assert_eq!(meta.remaining_at(deadline), Some(Duration::ZERO));
        assert_eq!(meta.remaining_at(later), Some(Duration::ZERO));
    }
}
