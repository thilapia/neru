mod error;

/// A command whose arguments borrow from the request bytes.
#[derive(Debug, PartialEq, Eq)]
pub enum Command<'a> {
    /// Reads the value for a key.
    Get {
        /// The binary lookup key.
        key: &'a [u8],
    },

    /// Stores a value under a key.
    Set {
        /// The binary storage key.
        key: &'a [u8],

        /// The binary value to store.
        value: &'a [u8],
    },
}
