mod backend;
mod error;
mod frame;

pub(in crate::parser) use backend::*;
pub use error::ParseError;
pub use frame::Frame;

use crate::parser::frame::Array;

pub(crate) struct Parser {
    backend: SelectedBackend,
}

impl Parser {
    /// Selects an available SIMD backend or falls back to scalar scanning.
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

    /// Parses one RESP2 frame and returns it with the number of bytes it occupies.
    ///
    /// Byte payloads and array contents borrow from `input`.
    ///
    /// Arrays are validated through their last child before being returned.
    ///
    /// Returns `Ok(None)` for incomplete input and `Err` for malformed input.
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
            b'*' => {
                let Some((header, header_len)) = self.read_line(body)? else {
                    return Ok(None);
                };
                let prefix_len = 1 + header_len;
                if header == b"-1" {
                    return Ok(Some((Frame::Array(None), prefix_len)));
                }

                let count = Self::parse_length(header)?;
                let children = &body[header_len..];
                let Some(children_len) = self.scan_array_children(children, count)? else {
                    return Ok(None);
                };

                let array = Array::new(&children[..children_len], count);
                Ok(Some((Frame::Array(Some(array)), prefix_len + children_len)))
            }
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

    /// Decodes a bulk length or array count from unsigned ASCII decimal digits.
    ///
    /// Returns `InvalidLength` for empty input, non-digit bytes, or `usize` overflow.
    /// Callers handle the `-1` null marker before calling this function.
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

    /// Validates `pending` child frames and returns the bytes they occupy.
    ///
    /// Nested headers consume one pending slot and add their children to the count.
    /// Returns `Ok(None)` if more bytes are needed to finish the scan.
    fn scan_array_children(
        &self,
        input: &[u8],
        mut pending: usize,
    ) -> Result<Option<usize>, ParseError> {
        let mut rest = input;

        while pending != 0 {
            match rest {
                [] => return Ok(None),
                [b'*', body @ ..] => {
                    let Some((header, header_len)) = self.read_line(body)? else {
                        return Ok(None);
                    };

                    pending -= 1;
                    if header != b"-1" {
                        let children = Self::parse_length(header)?;
                        pending = pending
                            .checked_add(children)
                            .ok_or(ParseError::InvalidLength)?;
                    }

                    rest = &body[header_len..];
                }
                _ => {
                    let Some((_, consumed)) = self.parse(rest)? else {
                        return Ok(None);
                    };

                    pending -= 1;

                    rest = &rest[consumed..];
                }
            }
        }

        Ok(Some(input.len() - rest.len()))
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
    fn parse_waits_for_every_child_in_a_nested_array() {
        let parser = Parser::new();
        let input = b"*2\r\n*1\r\n$3\r\nhey\r\n:7\r\n";

        for end in 0..input.len() {
            let prefix = &input[..end];
            assert!(parser.parse(prefix).unwrap().is_none(), "{prefix:?}");
        }
        assert!(matches!(
            parser.parse(input),
            Ok(Some((Frame::Array(Some(_)), consumed))) if consumed == input.len()
        ));
    }

    #[test]
    fn parse_rejects_invalid_array_counts_and_children() {
        let parser = Parser::new();

        for input in [
            b"*\r\n".as_slice(),
            b"*-2\r\n",
            b"*+1\r\n",
            b"*1\r\n*no\r\n",
        ] {
            assert!(
                matches!(parser.parse(input), Err(ParseError::InvalidLength)),
                "{input:?}"
            );
        }
        assert!(matches!(
            parser.parse(b"*1\r\n*1\r\n$1\r\nx\n"),
            Err(ParseError::InvalidTerminator)
        ));
        assert!(matches!(
            parser.parse(b"*1\r\n?"),
            Err(ParseError::InvalidType(b'?'))
        ));
    }

    #[test]
    fn parse_integer_handles_signed_boundaries_and_rejects_invalid_digits() {
        for (input, expected) in [
            (b"+007".as_slice(), 7),
            (b"-0", 0),
            (b"9223372036854775807", i64::MAX),
            (b"-9223372036854775808", i64::MIN),
        ] {
            assert_eq!(Parser::parse_integer(input).unwrap(), expected);
        }

        for input in [
            b"".as_slice(),
            b"-",
            b"+ 1",
            b"9223372036854775808",
            b"-9223372036854775809",
            b"99999999999999999999",
        ] {
            assert!(matches!(
                Parser::parse_integer(input),
                Err(ParseError::InvalidInteger)
            ));
        }
    }

    #[test]
    fn parse_length_accepts_usize_max_and_rejects_signs_and_overflow() {
        let max = usize::MAX.to_string();
        let overflow = format!("{max}0");

        assert_eq!(Parser::parse_length(b"000").unwrap(), 0);
        assert_eq!(Parser::parse_length(b"0012").unwrap(), 12);
        assert_eq!(Parser::parse_length(max.as_bytes()).unwrap(), usize::MAX);

        for input in [b"".as_slice(), b"-1", b"+1", b"1x", overflow.as_bytes()] {
            assert!(matches!(
                Parser::parse_length(input),
                Err(ParseError::InvalidLength)
            ));
        }
    }

    #[test]
    fn scan_array_children_stops_at_the_requested_count() {
        let parser = Parser::new();
        let input = b"*0\r\n*-1\r\n:7\r\n?";

        assert_eq!(parser.scan_array_children(input, 0).unwrap(), Some(0));
        assert_eq!(parser.scan_array_children(input, 1).unwrap(), Some(4));
        assert_eq!(parser.scan_array_children(input, 2).unwrap(), Some(9));
        assert_eq!(parser.scan_array_children(input, 3).unwrap(), Some(13));
        assert_eq!(parser.scan_array_children(&input[..9], 3).unwrap(), None);
    }

    #[test]
    fn scan_array_children_rejects_pending_count_overflow() {
        let parser = Parser::new();
        let header = format!("*{}\r\n", usize::MAX);

        assert_eq!(
            parser.scan_array_children(header.as_bytes(), 1).unwrap(),
            None
        );
        assert!(matches!(
            parser.scan_array_children(header.as_bytes(), 2),
            Err(ParseError::InvalidLength)
        ));
    }

    #[test]
    fn scan_array_children_handles_deep_nesting() {
        let parser = Parser::new();
        let mut input = b"*1\r\n".repeat(16_384);
        input.extend_from_slice(b":7\r\n");

        assert_eq!(
            parser.scan_array_children(&input, 1).unwrap(),
            Some(input.len())
        );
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
