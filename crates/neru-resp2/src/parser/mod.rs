mod backend;
mod error;
mod frame;

pub(in crate::parser) use backend::*;
pub use error::ParseError;
pub use frame::Frame;

pub(crate) struct Parser {
    backend: SelectedBackend,
}

impl Parser {
    pub(crate) fn new() -> Self {
        #[cfg(all(feature = "avx512", target_arch = "x86_64"))]
        if let Some(backend) = backend::Avx512Backend::detect() {
            return Self {
                backend: SelectedBackend::Avx512(backend),
            };
        }

        #[cfg(all(feature = "neon", target_arch = "aarch64"))]
        if let Some(backend) = backend::NeonBackend::detect() {
            return Self {
                backend: SelectedBackend::Neon(backend),
            };
        }

        Self {
            backend: SelectedBackend::Cpu(CpuBackend),
        }
    }

    pub(crate) fn parse<'a>(
        &self,
        input: &'a [u8],
    ) -> Result<Option<(Frame<'a>, usize)>, ParseError> {
        todo!("parse a RESP2 frame")
    }

    fn read_line<'a>(&self, input: &'a [u8]) -> Result<Option<(&'a [u8], usize)>, ParseError> {
        let Some(index) = self.backend.find_line_break(input) else {
            return Ok(None);
        };

        match &input[index..] {
            [b'\r', b'\n', ..] => Ok(Some((&input[..index], index + 2))),
            [b'\r'] => Ok(None),
            _ => Err(ParseError::InvalidTerminator),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ParseError, Parser};

    #[test]
    fn read_line_borrows_payload_and_consumes_only_the_first_line() {
        let parser = Parser::new();
        let input = b"OK\r\n:42\r\n";

        let (line, consumed) = parser.read_line(input).unwrap().unwrap();

        assert_eq!(line, b"OK");
        assert_eq!(line.as_ptr(), input.as_ptr());
        assert_eq!(consumed, 4);
        assert_eq!(&input[consumed..], b":42\r\n");
    }

    #[test]
    fn read_line_accepts_an_empty_line() {
        let parser = Parser::new();

        let (line, consumed) = parser.read_line(b"\r\n").unwrap().unwrap();

        assert!(line.is_empty());
        assert_eq!(consumed, 2);
    }

    #[test]
    fn read_line_waits_for_an_incomplete_terminator() {
        let parser = Parser::new();

        for input in [b"".as_slice(), b"OK", b"OK\r"] {
            assert!(parser.read_line(input).unwrap().is_none(), "{input:?}");
        }
    }

    #[test]
    fn read_line_rejects_a_malformed_terminator_before_a_valid_one() {
        let parser = Parser::new();

        for input in [b"OK\nNEXT\r\n".as_slice(), b"OK\rX\r\n"] {
            assert!(
                matches!(parser.read_line(input), Err(ParseError::InvalidTerminator)),
                "{input:?}"
            );
        }
    }
}
