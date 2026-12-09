use std::fmt;
use std::io::Write;

/// Inline RESP2 line for an integer reply or bulk length.
pub(in crate::net::redis) struct FormattedLine {
    /// Space for the marker, a 64-bit decimal integer, and CRLF.
    bytes: [u8; 24],

    /// Number of bytes written by the formatter.
    len: usize,
}

impl FormattedLine {
    /// Formats the marker and number without allocating a buffer.
    pub(super) fn new(marker: char, value: impl fmt::Display) -> Self {
        let mut bytes = [0; 24];
        let mut output = &mut bytes[..];

        write!(output, "{marker}{value}\r\n").expect("a RESP2 numeric line fits in 24 bytes");
        let len = 24 - output.len();

        Self { bytes, len }
    }

    /// Borrows the formatted RESP2 line.
    pub(super) fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}
