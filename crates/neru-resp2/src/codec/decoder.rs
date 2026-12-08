use crate::codec::CodecError;
use crate::parser::{Frame, Parser};
use std::num::NonZeroUsize;

/// Reads one borrowed RESP2 frame at a time from a caller-owned buffer.
pub struct Decoder {
    /// Parser used for frame validation and child traversal.
    pub(in crate::codec) parser: Parser,

    /// Maximum wire length of a single frame, including its headers and terminators.
    max_frame_len: NonZeroUsize,
}

impl Decoder {
    pub fn new(max_frame_len: NonZeroUsize) -> Self {
        Self {
            parser: Parser::new(),
            max_frame_len,
        }
    }

    /// Returns the first complete frame and its wire length without consuming input.
    ///
    /// Returns `Ok(None)` for incomplete input below the size limit and an error for malformed
    /// input or a frame that cannot fit within the limit.
    pub fn peek<'a>(&self, src: &'a [u8]) -> Result<Option<(Frame<'a>, usize)>, CodecError> {
        let limit = self.max_frame_len.get();
        let result = self.parser.parse(&src[..src.len().min(limit)])?;

        if result.is_none() && src.len() >= limit {
            return Err(CodecError::FrameTooLarge);
        }

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ParseError;

    #[test]
    fn peek_limits_one_frame_even_when_more_frames_are_buffered() {
        let decoder = Decoder::new(NonZeroUsize::new(5).unwrap());

        assert!(matches!(
            decoder.peek(b"+OK\r\n:7\r\n"),
            Ok(Some((Frame::SimpleString(b"OK"), 5)))
        ));
        assert!(matches!(
            decoder.peek(b"+LONG\r\n"),
            Err(CodecError::FrameTooLarge)
        ));
    }

    #[test]
    fn peek_distinguishes_incomplete_and_malformed_frames() {
        let decoder = Decoder::new(NonZeroUsize::new(16).unwrap());

        assert!(decoder.peek(b"$2\r\nx").unwrap().is_none());
        assert!(matches!(
            decoder.peek(b"$2\r\nxy\r!"),
            Err(CodecError::Parse(ParseError::InvalidTerminator))
        ));
    }
}
