use crate::Revision;

/// Describes why a mutation completed without publishing a new revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnchangedReason {
    /// The record did not satisfy the requested guard.
    GuardRejected,

    /// The requested operation requires a live record, but none exists.
    Missing,

    /// The proposed deadline did not satisfy its condition.
    DeadlineRejected,

    /// The requested deadline state is already in effect.
    DeadlineUnchanged,
}

/// The logical effect of a completed mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    /// The mutation was published with a new revision.
    Applied(Revision),

    /// The mutation was evaluated without changing the record.
    Unchanged(UnchangedReason),
}

/// The result of a successfully evaluated mutation.
///
/// The previous live record is retained only when requested and available, independently of whether
/// the mutation was applied.
#[derive(Debug)]
#[must_use = "check whether the mutation was applied"]
pub struct Outcome<L> {
    /// The logical effect of the mutation.
    pub effect: Effect,

    /// The previous live record, when requested and available.
    pub previous: Option<L>,
}

impl<L> Outcome<L> {
    /// Returns whether the mutation published a new revision.
    #[inline]
    #[must_use]
    pub const fn is_applied(&self) -> bool {
        matches!(self.effect, Effect::Applied(_))
    }

    /// Returns the revision published by this mutation, if any.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> Option<Revision> {
        match self.effect {
            Effect::Applied(revision) => Some(revision),
            Effect::Unchanged(_) => None,
        }
    }

    /// Returns why the mutation left the record unchanged.
    #[inline]
    #[must_use]
    pub const fn unchanged_reason(&self) -> Option<UnchangedReason> {
        match self.effect {
            Effect::Applied(_) => None,
            Effect::Unchanged(reason) => Some(reason),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU64;
    use std::rc::Rc;

    fn revision(sequence: u64) -> Revision {
        Revision {
            lineage: 1,
            partition: 0,
            sequence: NonZeroU64::new(sequence).unwrap(),
        }
    }

    #[test]
    fn applied_outcome_exposes_its_revision() {
        let revision = revision(42);

        let outcome = Outcome::<()> {
            effect: Effect::Applied(revision),
            previous: None,
        };

        assert!(outcome.is_applied());
        assert_eq!(outcome.revision(), Some(revision));
        assert_eq!(outcome.unchanged_reason(), None);
        assert!(outcome.previous.is_none());
    }

    #[test]
    fn unchanged_outcomes_have_no_published_revision() {
        let reasons = [
            UnchangedReason::GuardRejected,
            UnchangedReason::Missing,
            UnchangedReason::DeadlineRejected,
            UnchangedReason::DeadlineUnchanged,
        ];

        for reason in reasons {
            let outcome = Outcome::<()> {
                effect: Effect::Unchanged(reason),
                previous: None,
            };

            assert!(!outcome.is_applied());
            assert_eq!(outcome.revision(), None);
            assert_eq!(outcome.unchanged_reason(), Some(reason),);
        }
    }

    #[test]
    fn rejected_mutation_can_return_previous_record() {
        let previous = Vec::from(b"existing value");

        let outcome = Outcome {
            effect: Effect::Unchanged(UnchangedReason::GuardRejected),
            previous: Some(previous),
        };

        assert!(!outcome.is_applied());
        assert_eq!(
            outcome.previous.as_deref(),
            Some(b"existing value".as_slice()),
        );
    }

    #[test]
    fn inspecting_effect_preserves_previous_record() {
        let outcome = Outcome {
            effect: Effect::Applied(revision(42)),
            previous: Some(Vec::from(b"previous")),
        };

        let effect = outcome.effect;

        assert!(matches!(effect, Effect::Applied(_)));
        assert!(outcome.is_applied());
        assert_eq!(outcome.previous.as_deref(), Some(b"previous".as_slice()),);
    }

    #[test]
    fn previous_record_survives_original_owner() {
        let stored = Rc::new(*b"previous");

        let observer = Rc::downgrade(&stored);

        let outcome = Outcome {
            effect: Effect::Applied(revision(42)),
            previous: Some(Rc::clone(&stored)),
        };

        drop(stored);

        assert!(observer.upgrade().is_some());
        assert_eq!(outcome.previous.as_deref(), Some(b"previous"),);

        drop(outcome);

        assert!(observer.upgrade().is_none());
    }
}
