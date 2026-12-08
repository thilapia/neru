use crate::codec::decoder::Decoder;
use crate::parser::Parser;
use crate::{Array, Frame};

/// A cursor over the direct children of a validated RESP2 array.
#[derive(Clone, Copy)]
pub struct ArrayChildren<'decoder, 'input> {
    /// Parser borrowed from the decoder.
    parser: &'decoder Parser,

    /// Wire bytes for the children left to visit.
    remaining: &'input [u8],

    /// Number of direct children left to visit.
    count: usize,
}

impl<'input> ArrayChildren<'_, 'input> {
    /// Returns the remaining encoded children and their count.
    pub(crate) fn remaining_parts(&self) -> (&'input [u8], usize) {
        (self.remaining, self.count)
    }
}

impl Decoder {
    /// Iterates over direct children while borrowing their payloads from the input.
    pub fn children<'input>(&self, array: Array<'input>) -> ArrayChildren<'_, 'input> {
        let (remaining, count) = array.into_parts();
        ArrayChildren {
            parser: &self.parser,
            remaining,
            count,
        }
    }
}

impl<'input> Iterator for ArrayChildren<'_, 'input> {
    type Item = Frame<'input>;

    /// Advances past one child frame and returns its borrowed view.
    ///
    /// # Panics
    ///
    /// May panic if the array was constructed with invalid children or a count larger than the
    /// number of encoded children.
    fn next(&mut self) -> Option<Self::Item> {
        if self.count == 0 {
            return None;
        }

        let (frame, used) = self
            .parser
            .parse(self.remaining)
            .expect("array children were validated")
            .expect("a validated array contains all its children");

        self.remaining = &self.remaining[used..];
        self.count -= 1;

        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::{Buf, BytesMut};
    use std::num::NonZeroUsize;

    #[test]
    fn children_borrow_binary_arguments_from_a_fragmented_pipeline() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());
        let mut src = BytesMut::from(&b"*2\r\n$3\r\nGET\r\n$2\r\n\x00"[..]);
        assert!(decoder.peek(&src).unwrap().is_none());

        src.extend_from_slice(b"\xff\r\n+OK\r\n");
        let (Frame::Array(Some(array)), used) = decoder.peek(&src).unwrap().unwrap() else {
            panic!("expected an array");
        };
        let mut children = decoder.children(array);
        assert!(matches!(
            children.next(),
            Some(Frame::BulkString(Some(b"GET")))
        ));

        let Some(Frame::BulkString(Some(key))) = children.next() else {
            panic!("expected a bulk key");
        };
        assert_eq!(key, b"\x00\xff");
        assert_eq!(key.as_ptr(), src[17..].as_ptr());
        assert!(children.next().is_none());

        src.advance(used);
        assert_eq!(&src[..], b"+OK\r\n");
    }

    #[test]
    fn children_yield_a_nested_array_as_one_child() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());
        let (Frame::Array(Some(array)), _) =
            decoder.peek(b"*2\r\n*1\r\n:7\r\n:8\r\n").unwrap().unwrap()
        else {
            panic!("expected an array");
        };

        let mut children = decoder.children(array);
        let Some(Frame::Array(Some(nested))) = children.next() else {
            panic!("expected a nested array");
        };
        let mut nested_children = decoder.children(nested);
        assert!(matches!(nested_children.next(), Some(Frame::Integer(7))));
        assert!(nested_children.next().is_none());
        assert!(matches!(children.next(), Some(Frame::Integer(8))));
        assert!(children.next().is_none());
    }
}
