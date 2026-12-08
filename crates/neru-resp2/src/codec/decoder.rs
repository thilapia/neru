use crate::codec::CodecError;
use crate::parser::{Frame, ParseError, Parser};
use std::num::NonZeroUsize;

pub struct Decoder {
    parser: Parser,
    max_frame_len: NonZeroUsize,
}

impl Decoder {
    pub fn new(max_frame_len: NonZeroUsize) -> Self {
        Self {
            parser: Parser::new(),
            max_frame_len,
        }
    }

    pub fn peek<'a>(&self, src: &'a [u8]) -> Result<Option<(Frame<'a>, usize)>, CodecError> {
        let limit = self.max_frame_len.get();
        let result = self.parser.parse(&src[..src.len().min(limit)])?;

        if result.is_none() && src.len() >= limit {
            return Err(CodecError::FrameTooLarge);
        }

        Ok(result)
    }
}
