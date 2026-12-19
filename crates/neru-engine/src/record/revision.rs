//! A revision helps us implement OCC (Optimistic Concurrency Control). Assuming that conflicting
//! modifications may be infrequent enough that detecting conflicts and retrying is preferable to
//! holding a lock throughout the whole operation.

use std::num::NonZeroU64;

/// Identifies a committed mutation within a database lineage and logical partition.
///
/// Revisions are opaque tokens intended for equality comparisons and conditional mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Revision {
    /// Identifies the database history this revision belongs to.
    ///
    /// This plays an important role in disaster recovery as a restored fork receive a new lineage,
    /// preventing revisions from the original database from accidentally matching revisions in the
    /// fork.
    pub(crate) lineage: u64,

    /// Identifies the logical partition that committed the mutation.
    pub(crate) partition: u32,

    /// Monotonically increasing mutation sequence within the partition.
    ///
    /// We enforce [NonZeroU64] to guarantee the invariant that a published record can never,
    /// legitimately, have a sequence of zero.
    pub(crate) sequence: NonZeroU64,
}

#[cfg(test)]
mod tests {
    use super::Revision;
    use std::num::NonZeroU64;

    fn revision(lineage: u64, partition: u32, sequence: u64) -> Revision {
        Revision {
            lineage,
            partition,
            sequence: NonZeroU64::new(sequence).unwrap(),
        }
    }

    #[test]
    fn identical_revisions_are_equal() {
        let first = revision(1, 0, 42);
        let second = revision(1, 0, 42);

        assert_eq!(first, second);
    }

    #[test]
    fn different_sequences_are_distinct() {
        let first = revision(1, 0, 42);
        let second = revision(1, 0, 43);

        assert_ne!(first, second);
    }

    #[test]
    fn different_partitions_are_distinct() {
        let first = revision(1, 0, 42);
        let second = revision(1, 1, 42);

        assert_ne!(first, second);
    }

    #[test]
    fn different_lineages_are_distinct() {
        let first = revision(1, 0, 42);
        let second = revision(2, 0, 42);

        assert_ne!(first, second);
    }
}
