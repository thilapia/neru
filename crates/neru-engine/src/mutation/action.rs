use crate::mutation::expiry::{DeadlineCondition, Expiry, PutExpiry};

/// A requested mutation of a single record.
///
/// Payloads are borrowed from the caller and remain under the caller's ownership until the mutation
/// completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action<'a> {
    /// Inserts a new record or replaces an existing record.
    Put {
        /// The binary payload to store.
        value: &'a [u8],

        /// Determines how this operation affects expiration.
        expiry: PutExpiry,
    },

    /// Removes an existing record.
    Remove,

    /// Establishes or replaces an existing record's deadline.
    SetExpiry {
        /// The requested expiration.
        expiry: Expiry,

        /// The condition governing the deadline change.
        condition: DeadlineCondition,
    },

    /// Removes and existing record's expiration deadline.
    ClearExpiry,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn put_borrows_the_original_payload() {
        let payload = Vec::from(b"hello");

        let action = Action::Put {
            value: &payload,
            expiry: PutExpiry::Clear,
        };

        let Action::Put { value, .. } = action else {
            panic!("expected a put action");
        };

        assert_eq!(value.as_ptr(), payload.as_ptr());
        assert_eq!(value.len(), payload.len());
    }

    #[test]
    fn copying_a_put_preserves_the_payload_pointer() {
        let payload = Vec::from(b"hello");

        let first = Action::Put {
            value: &payload,
            expiry: PutExpiry::Keep,
        };

        let second = first;

        let Action::Put { value: a, .. } = first else {
            panic!("expected a put action");
        };

        let Action::Put { value: b, .. } = second else {
            panic!("expected a put action");
        };

        assert_eq!(a.as_ptr(), b.as_ptr());
    }
}
