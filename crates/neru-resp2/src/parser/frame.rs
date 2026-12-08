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
