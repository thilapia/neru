/// A RESP2 value whose byte payloads borrow from the input.
#[derive(Debug)]
pub enum Frame<'a> {
    /// A RESP2 integer (`:`).
    Integer(
        /// The decoded signed value.
        i64,
    ),

    /// A RESP2 simple string (`+`).
    SimpleString(
        /// The line contents without the marker or CRLF.
        &'a [u8],
    ),

    /// A RESP2 bulk string (`$`).
    BulkString(
        /// The binary payload, or `None` for a null bulk string.
        Option<&'a [u8]>,
    ),

    /// A RESP2 array (`*`).
    Array(
        /// The array view, or `None` for a null array.
        Option<Array<'a>>,
    ),

    /// A RESP2 error reply (`-`).
    Error(
        /// The error message without the marker or CRLF.
        &'a [u8],
    ),
}

/// A borrowed view of a RESP2 array.
#[derive(Debug)]
pub struct Array<'a> {
    /// The encoded child frames, excluding the array header.
    encoded_children: &'a [u8],

    /// The number of direct children.
    len: usize,
}

impl<'a> Array<'a> {
    /// Wraps encoded child frames and their direct element count without copying.
    ///
    /// The caller supplies a validated slice containing exactly `len` children.
    pub fn new(encoded_children: &'a [u8], len: usize) -> Self {
        Self {
            encoded_children,
            len,
        }
    }

    /// Returns the encoded children and their direct element count.
    pub(crate) fn into_parts(self) -> (&'a [u8], usize) {
        (self.encoded_children, self.len)
    }
}

#[cfg(test)]
mod tests {
    use super::Frame;
    use crate::parser::Parser;

    #[test]
    fn parse_borrows_nested_array_children_and_leaves_the_next_frame() {
        let parser = Parser::new();
        let input = b"*3\r\n*2\r\n:7\r\n*0\r\n*-1\r\n$-1\r\n+OK\r\n";

        let (Frame::Array(Some(array)), consumed) = parser.parse(input).unwrap().unwrap() else {
            panic!("expected an array");
        };

        assert_eq!(array.len, 3);
        assert_eq!(array.encoded_children, b"*2\r\n:7\r\n*0\r\n*-1\r\n$-1\r\n");
        assert_eq!(array.encoded_children.as_ptr(), input[4..].as_ptr());
        assert_eq!(consumed, 26);
        assert_eq!(&input[consumed..], b"+OK\r\n");
    }

    #[test]
    fn parse_distinguishes_null_and_empty_arrays() {
        let parser = Parser::new();
        let input = b"*-1\r\n*0\r\n:7\r\n";

        assert!(matches!(
            parser.parse(input),
            Ok(Some((Frame::Array(None), 5)))
        ));

        let (Frame::Array(Some(array)), consumed) = parser.parse(&input[5..]).unwrap().unwrap()
        else {
            panic!("expected an empty array");
        };
        assert_eq!(array.len, 0);
        assert!(array.encoded_children.is_empty());
        assert_eq!(consumed, 4);
    }
}
