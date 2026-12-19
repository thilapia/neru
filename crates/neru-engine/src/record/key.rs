/// A borrowed identifier for a record within a collection.
///
/// Both the collection identifier and the binary key participate in record identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyRef<'a> {
    /// The collection containing this record.
    pub collection: u32,

    /// The binary key within the collection.
    pub bytes: &'a [u8],
}

impl<'a> KeyRef<'a> {
    /// Creates a borrowed record identifier without allocating heap memory.
    ///
    /// We don't `always` enforce the inline attribute as that can increase cache pressure and
    /// increase executable size.
    #[inline]
    pub const fn new(collection: u32, bytes: &'a [u8]) -> Self {
        Self { collection, bytes }
    }
}

#[cfg(test)]
mod tests {
    use super::KeyRef;

    #[test]
    fn equal_keys_have_equal_identity() {
        let first = KeyRef::new(1, b"hello");
        let second = KeyRef::new(1, b"hello");

        assert_eq!(first, second);
    }

    #[test]
    fn collections_isolate_identical_keys() {
        let first = KeyRef::new(1, b"hello");
        let second = KeyRef::new(2, b"hello");

        assert_ne!(first, second);
    }

    #[test]
    fn keys_support_arbitrary_binary_data() {
        let bytes = [0x00, 0xFF, 0x80, 0x01];

        let key = KeyRef::new(0, &bytes);

        assert_eq!(key.bytes, &bytes);
    }

    #[test]
    fn constructing_a_key_borrows_the_original_bytes() {
        let bytes = Vec::from(b"hello");

        let key = KeyRef::new(0, &bytes);

        assert_eq!(key.bytes.as_ptr(), bytes.as_ptr());
    }
}
