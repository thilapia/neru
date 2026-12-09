mod bulk_payload;
mod formatted_line;

use bulk_payload::BulkPayload;
use bytes::Bytes;
use formatted_line::FormattedLine;
use neru_store::ReadLease;
use std::borrow::Cow;

/// A scalar RESP2 reply with owned backing for any borrowed I/O slices.
pub(super) enum Reply {
    /// A complete fixed response line.
    Static(&'static [u8]),

    /// A complete inline integer line.
    Integer(FormattedLine),

    /// A single error line without its marker or terminator.
    Error(Cow<'static, str>),

    /// A length line and an independently owned payload.
    Bulk {
        /// RESP2 bulk length line.
        header: FormattedLine,
        /// Payload retained through socket writes.
        payload: BulkPayload,
    },
}

impl Reply {
    /// The acknowledgment for a successful SET.
    pub(super) const OK: Self = Self::Static(b"+OK\r\n");

    /// The response to PING without an argument.
    pub(super) const PONG: Self = Self::Static(b"+PONG\r\n");

    /// The nil bulk reply for a missing value or a skipped SET.
    pub(super) const NIL: Self = Self::Static(b"$-1\r\n");

    /// Formats an integer reply inline.
    pub(super) fn integer(value: i64) -> Self {
        Self::Integer(FormattedLine::new(':', value))
    }

    /// Takes ownership of a request slice for a zero-copy echo.
    pub(super) fn echo(bytes: Bytes) -> Self {
        Self::bulk(BulkPayload::Echo(bytes))
    }

    /// Takes ownership of a store lease, or returns nil for a missing value.
    pub(super) fn value(lease: Option<ReadLease>) -> Self {
        lease.map_or(Self::NIL, |lease| Self::bulk(BulkPayload::Value(lease)))
    }

    /// Builds the bulk length line without copying the payload.
    fn bulk(payload: BulkPayload) -> Self {
        let header = FormattedLine::new('$', payload.as_ref().len());
        Self::Bulk { header, payload }
    }

    /// Borrows RESP2 wire slices in transmission order.
    pub(super) fn parts(&self) -> [&[u8]; 3] {
        match self {
            Self::Static(wire) => [wire, &[], &[]],
            Self::Integer(line) => [line.as_slice(), &[], &[]],
            Self::Error(message) => [b"-", message.as_bytes(), b"\r\n"],
            Self::Bulk { header, payload } => [header.as_slice(), payload.as_ref(), b"\r\n"],
        }
    }

    /// Returns the full wire length for pending-output accounting.
    pub(super) fn wire_len(&self) -> usize {
        self.parts().iter().map(|part| part.len()).sum()
    }
}
