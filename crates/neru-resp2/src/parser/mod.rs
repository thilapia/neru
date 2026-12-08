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

    /// Parses one RESP2 frame and returns it with the total bytes consumed.
    ///
    /// Byte payloads borrow from `input`.
    ///
    /// Returns `Ok(None)` for incomplete input and `Err` for malformed input.
    ///
    /// # Panics
    ///
    /// Array parsing is currently unimplemented.
    pub(crate) fn parse<'a>(
        &self,
        input: &'a [u8],
    ) -> Result<Option<(Frame<'a>, usize)>, ParseError> {
        let Some((&marker, body)) = input.split_first() else {
            return Ok(None);
        };

        match marker {
            b'+' | b'-' => {
                let Some((line, consumed)) = self.read_line(body)? else {
                    return Ok(None);
                };

                let frame = if marker == b'+' {
                    Frame::SimpleString(line)
                } else {
                    Frame::Error(line)
                };

                Ok(Some((frame, consumed + 1)))
            }
            b':' => {
                let Some((line, consumed)) = self.read_line(body)? else {
                    return Ok(None);
                };

                let value = Self::parse_integer(line)?;
                Ok(Some((Frame::Integer(value), consumed + 1)))
            }
            b'$' => {
                let Some((header, header_len)) = self.read_line(body)? else {
                    return Ok(None);
                };

                if header == b"-1" {
                    return Ok(Some((Frame::BulkString(None), 1 + header_len)));
                }

                let len = Self::parse_length(header)?;
                let Some((payload, tail)) = body[header_len..].split_at_checked(len) else {
                    return Ok(None);
                };

                match tail {
                    [b'\r', b'\n', ..] => {
                        let consumed = 1 + header_len + len + 2;
                        Ok(Some((Frame::BulkString(Some(payload)), consumed)))
                    }
                    [] | [b'\r'] => Ok(None),
                    _ => Err(ParseError::InvalidTerminator),
                }
            }
            b'*' => todo!("parse integer, bulk string, and array frames"),
            _ => Err(ParseError::InvalidType(marker)),
        }
    }

    /// Borrows the first line without its CRLF and counts the bytes including CRLF.
    ///
    /// Returns `Ok(None)` for an incomplete line and `Err` for an invalid terminator.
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

    /// Parses ASCII decimal digits with an optional leading `+` or `-` as an `i64`.
    ///
    /// Returns an error for missing digits, non-digit bytes, or overflow.
    fn parse_integer(input: &[u8]) -> Result<i64, ParseError> {
        let (negative, digits) = match input {
            [b'-', digits @ ..] => (true, digits),
            [b'+', digits @ ..] => (false, digits),
            digits => (false, digits),
        };

        if digits.is_empty() {
            return Err(ParseError::InvalidInteger);
        }

        let mut value = 0_i64;
        for &byte in digits {
            let digit = byte.wrapping_sub(b'0');
            if digit > 9 {
                return Err(ParseError::InvalidInteger);
            }

            value = value
                .checked_mul(10)
                .and_then(|value| value.checked_sub(i64::from(digit)))
                .ok_or(ParseError::InvalidInteger)?;
        }

        if negative {
            Ok(value)
        } else {
            value.checked_neg().ok_or(ParseError::InvalidInteger)
        }
    }

    /// Decodes an unsigned ASCII decimal length as a `usize`.
    ///
    /// Returns `InvalidLength` for empty input, non-digit bytes, or overflow.
    fn parse_length(input: &[u8]) -> Result<usize, ParseError> {
        if input.is_empty() {
            return Err(ParseError::InvalidLength);
        }

        let mut len = 0_usize;
        for &byte in input {
            let digit = byte.wrapping_sub(b'0');
            if digit > 9 {
                return Err(ParseError::InvalidLength);
            }

            len = len
                .checked_mul(10)
                .and_then(|len| len.checked_add(usize::from(digit)))
                .ok_or(ParseError::InvalidLength)?;
        }

        Ok(len)
    }
}

#[cfg(test)]
mod tests {
    use super::{Frame, ParseError, Parser};

    #[test]
    fn parse_borrows_simple_strings_and_errors_from_pipelined_input() {
        let parser = Parser::new();
        let input = b"+OK\r\n-ERR nope\r\n";

        let (Frame::SimpleString(line), consumed) = parser.parse(input).unwrap().unwrap() else {
            panic!("expected a simple string");
        };
        assert_eq!(line, b"OK");
        assert_eq!(line.as_ptr(), input[1..].as_ptr());
        assert_eq!(consumed, 5);

        let remaining = &input[consumed..];
        let (Frame::Error(line), consumed) = parser.parse(remaining).unwrap().unwrap() else {
            panic!("expected an error reply");
        };
        assert_eq!(line, b"ERR nope");
        assert_eq!(line.as_ptr(), remaining[1..].as_ptr());
        assert_eq!(consumed, 11);
    }

    #[test]
    fn parse_waits_for_complete_simple_strings_and_errors() {
        let parser = Parser::new();

        for input in [b"+OK\r\n".as_slice(), b"-ERR nope\r\n"] {
            for end in 0..input.len() {
                let prefix = &input[..end];
                assert!(parser.parse(prefix).unwrap().is_none(), "{prefix:?}");
            }
        }
    }

    #[test]
    fn parse_rejects_invalid_terminators_in_simple_strings_and_errors() {
        let parser = Parser::new();

        for input in [b"+OK\n".as_slice(), b"-ERR nope\rX"] {
            assert!(
                matches!(parser.parse(input), Err(ParseError::InvalidTerminator)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn parse_reads_pipelined_integers_within_the_i64_range() {
        let parser = Parser::new();
        let mut input =
            b":0\r\n:+42\r\n:-7\r\n:9223372036854775807\r\n:-9223372036854775808\r\n".as_slice();

        for (expected, expected_bytes) in [(0, 4), (42, 6), (-7, 5), (i64::MAX, 22), (i64::MIN, 23)]
        {
            let (Frame::Integer(value), consumed) = parser.parse(input).unwrap().unwrap() else {
                panic!("expected an integer");
            };
            assert_eq!(value, expected);
            assert_eq!(consumed, expected_bytes);
            input = &input[consumed..];
        }
        assert!(input.is_empty());
    }

    #[test]
    fn parse_rejects_malformed_and_out_of_range_integers() {
        let parser = Parser::new();

        for input in [
            b":\r\n".as_slice(),
            b":+\r\n",
            b":-\r\n",
            b":1a\r\n",
            b":\xff\r\n",
            b":9223372036854775808\r\n",
            b":-9223372036854775809\r\n",
        ] {
            assert!(
                matches!(parser.parse(input), Err(ParseError::InvalidInteger)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn parse_waits_for_a_complete_integer_line() {
        let parser = Parser::new();
        let input = b":-42\r\n";

        for end in 0..input.len() {
            let prefix = &input[..end];
            assert!(parser.parse(prefix).unwrap().is_none(), "{prefix:?}");
        }
        assert!(matches!(
            parser.parse(b":42\n"),
            Err(ParseError::InvalidTerminator)
        ));
    }

    #[test]
    fn parse_borrows_binary_bulk_payload_and_leaves_the_next_frame() {
        let parser = Parser::new();
        let input = b"$4\r\n\x00\r\n\xff\r\n+OK\r\n";

        let (Frame::BulkString(Some(payload)), consumed) = parser.parse(input).unwrap().unwrap()
        else {
            panic!("expected a bulk string");
        };
        assert_eq!(payload, b"\x00\r\n\xff");
        assert_eq!(payload.as_ptr(), input[4..].as_ptr());
        assert_eq!(consumed, 10);
        assert_eq!(&input[consumed..], b"+OK\r\n");
    }

    #[test]
    fn parse_distinguishes_null_and_empty_bulk_strings() {
        let parser = Parser::new();
        let input = b"$-1\r\n$0\r\n\r\n";

        assert!(matches!(
            parser.parse(input),
            Ok(Some((Frame::BulkString(None), 5)))
        ));
        assert!(matches!(
            parser.parse(&input[5..]),
            Ok(Some((Frame::BulkString(Some(b"")), 6)))
        ));
    }

    #[test]
    fn parse_waits_for_the_bulk_header_payload_and_terminator() {
        let parser = Parser::new();
        let input = b"$4\r\na\r\nb\r\n";

        for end in 0..input.len() {
            let prefix = &input[..end];
            assert!(parser.parse(prefix).unwrap().is_none(), "{prefix:?}");
        }
    }

    #[test]
    fn parse_rejects_invalid_or_overflowing_bulk_lengths() {
        let parser = Parser::new();

        for input in [
            b"$\r\n".as_slice(),
            b"$-2\r\n",
            b"$+1\r\n",
            b"$1x\r\n",
            b"$340282366920938463463374607431768211456\r\n",
        ] {
            assert!(
                matches!(parser.parse(input), Err(ParseError::InvalidLength)),
                "{input:?}"
            );
        }
    }

    #[test]
    fn parse_rejects_invalid_bulk_terminators() {
        let parser = Parser::new();

        for input in [b"$1\n".as_slice(), b"$1\r\nx\n", b"$1\r\nx\rX"] {
            assert!(
                matches!(parser.parse(input), Err(ParseError::InvalidTerminator)),
                "{input:?}"
            );
        }
    }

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
