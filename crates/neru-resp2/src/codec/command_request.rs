use crate::CommandRanges;
use bytes::Bytes;

/// Owns a complete RESP2 command frame and its validated argument boundaries.
#[derive(Debug)]
pub struct CommandRequest {
    /// Backing wire bytes for every argument range.
    wire: Bytes,

    /// Command metadata relative to the wire bytes.
    ranges: CommandRanges,
}

impl CommandRequest {
    /// Associates ranges with the frame from which they were decoded.
    pub(super) fn new(wire: Bytes, ranges: CommandRanges) -> Self {
        Self { wire, ranges }
    }

    /// Returns the frame bytes for inspecting arguments while routing.
    pub fn bytes(&self) -> &Bytes {
        &self.wire
    }

    /// Returns the command kind and ranges into this request's frame.
    pub fn ranges(&self) -> &CommandRanges {
        &self.ranges
    }

    /// Transfers the frame and its metadata without cloning the byte handle.
    pub fn into_parts(self) -> (Bytes, CommandRanges) {
        (self.wire, self.ranges)
    }
}
