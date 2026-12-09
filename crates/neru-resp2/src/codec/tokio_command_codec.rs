use super::{CodecError, CommandRequest, Decoder, Encoder};
use crate::{CommandRanges, CommandValidationError, Frame};
use bytes::{Buf, BytesMut};
use std::num::NonZeroUsize;

/// Decodes RESP2 requests into owned frames with command argument ranges.
///
/// An invalid command in a complete frame is an item error. Malformed wire data or a frame that
/// exceeds the size limit is a codec error.
pub struct TokioCommandCodec {
    /// Validator and iterator source for incoming frames.
    decoder: Decoder,
}

impl TokioCommandCodec {
    /// Creates a command codec with a limit on each request's wire length.
    pub fn new(max_frame_len: NonZeroUsize) -> Self {
        Self {
            decoder: Decoder::new(max_frame_len),
        }
    }
}

impl tokio_util::codec::Decoder for TokioCommandCodec {
    type Item = Result<CommandRequest, CommandValidationError>;
    type Error = CodecError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        let Some((frame, used)) = self.decoder.peek(src)? else {
            return Ok(None);
        };

        let ranges = match CommandRanges::decode(&self.decoder, frame, &src[..used]) {
            Ok(ranges) => ranges,
            Err(error) => {
                src.advance(used);
                return Ok(Some(Err(error)));
            }
        };
        let wire = src.split_to(used).freeze();
        Ok(Some(Ok(CommandRequest::new(wire, ranges))))
    }
}

impl<'a> tokio_util::codec::Encoder<Frame<'a>> for TokioCommandCodec {
    type Error = CodecError;

    fn encode(&mut self, frame: Frame<'a>, dst: &mut BytesMut) -> Result<(), CodecError> {
        Encoder.encode(frame, dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CommandError, ExpireCondition, SetCondition, SetExpiry, TimeUnit};
    use std::time::Duration;
    use tokio_util::codec::Decoder as _;

    #[test]
    fn command_decode_moves_the_frame_and_preserves_argument_ranges() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let mut src = BytesMut::from(&b"*5\r\n$3\r\nSET\r\n$2\r\n\x00"[..]);
        assert!(codec.decode(&mut src).unwrap().is_none());
        src.extend_from_slice(b"\xff\r\n$0\r\n\r\n$2\r\nPX\r\n$2\r\n50\r\n*1\r\n$4\r\nPING\r\n");
        let frame_ptr = src.as_ptr();

        let request = codec.decode(&mut src).unwrap().unwrap().unwrap();
        let (wire, ranges) = request.into_parts();
        let CommandRanges::Set {
            key,
            value,
            expiry: SetExpiry::Relative(ttl),
            ..
        } = ranges
        else {
            panic!("expected SET with PX");
        };
        assert_eq!(wire.as_ptr(), frame_ptr);
        assert_eq!(&wire[key], b"\x00\xff");
        assert!(value.is_empty());
        assert_eq!(&wire[value.end..value.end + 2], b"\r\n");
        assert_eq!(ttl, Duration::from_millis(50));
        assert_eq!(&src[..], b"*1\r\n$4\r\nPING\r\n");
    }

    fn decode_command(args: &[&[u8]]) -> Result<CommandRanges, CommandValidationError> {
        let mut wire = BytesMut::from(format!("*{}\r\n", args.len()).as_bytes());
        for arg in args {
            wire.extend_from_slice(format!("${}\r\n", arg.len()).as_bytes());
            wire.extend_from_slice(arg);
            wire.extend_from_slice(b"\r\n");
        }
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(256).unwrap());
        codec
            .decode(&mut wire)
            .unwrap()
            .unwrap()
            .map(|request| request.into_parts().1)
    }

    #[test]
    fn set_validates_relative_absolute_and_preserved_expiration() {
        for (option, expected) in [
            (
                b"EX".as_slice(),
                SetExpiry::Relative(Duration::from_secs(25)),
            ),
            (b"PX", SetExpiry::Relative(Duration::from_millis(25))),
            (b"EXAT", SetExpiry::UnixTime(Duration::from_secs(25))),
            (b"PXAT", SetExpiry::UnixTime(Duration::from_millis(25))),
        ] {
            let command =
                decode_command(&[b"SET", b"k", b"v", b"GET", option, b"25", b"nX"]).unwrap();
            assert!(matches!(
                command,
                CommandRanges::Set { condition: SetCondition::IfMissing, return_previous: true, expiry, .. }
                if expiry == expected
            ));
        }
        assert!(matches!(
            decode_command(&[b"SET", b"k", b"v", b"KEEPTTL", b"XX"]).unwrap(),
            CommandRanges::Set {
                expiry: SetExpiry::Keep,
                condition: SetCondition::IfPresent,
                ..
            }
        ));
    }

    #[test]
    fn expire_carries_conditions_and_normalizes_nonpositive_lifetimes() {
        assert!(matches!(
            decode_command(&[b"EXPIRE", b"k", b"-2", b"lt", b"XX"]).unwrap(),
            CommandRanges::Expire {
                ttl: Duration::ZERO,
                condition: ExpireCondition::Less {
                    require_expiry: true
                },
                ..
            }
        ));
        assert!(matches!(
            decode_command(&[b"PEXPIRE", b"k", b"25", b"GT"]).unwrap(),
            CommandRanges::Expire { ttl, condition: ExpireCondition::Greater { require_expiry: false }, .. }
                if ttl == Duration::from_millis(25)
        ));
        assert!(matches!(
            decode_command(&[b"EXPIRE", b"k", b"1", b"NX", b"GT"]),
            Err(CommandValidationError::IncompatibleOptions("expire"))
        ));
        assert!(matches!(
            decode_command(&[b"PTTL", b"k"]).unwrap(),
            CommandRanges::Ttl {
                unit: TimeUnit::Milliseconds,
                ..
            }
        ));
        assert!(matches!(
            decode_command(&[b"TTL", b"k", b"extra"]),
            Err(CommandValidationError::Command(
                CommandError::InvalidArguments("ttl")
            ))
        ));
    }

    #[test]
    fn ttl_validation_rejects_invalid_and_overflowing_arguments() {
        for ttl in [
            b"".as_slice(),
            b"+1",
            b"01",
            b"-0",
            b"1.5",
            b"9223372036854775808",
        ] {
            assert!(matches!(
                decode_command(&[b"SET", b"k", b"v", b"PX", ttl]),
                Err(CommandValidationError::InvalidInteger)
            ));
        }
        for ttl in [b"0".as_slice(), b"-1", b"9223372036854776"] {
            assert!(matches!(
                decode_command(&[b"SETEX", b"k", ttl, b"v"]),
                Err(CommandValidationError::InvalidExpiration("setex"))
            ));
        }
        assert!(matches!(
            decode_command(&[b"SETEX", b"k", b"2", b"v"]).unwrap(),
            CommandRanges::SetEx { ttl, .. } if ttl == Duration::from_secs(2)
        ));
        assert!(matches!(
            decode_command(&[b"SET", b"k", b"v", b"KEEPTTL", b"PX", b"1"]),
            Err(CommandValidationError::Command(CommandError::Syntax))
        ));
    }

    #[test]
    fn invalid_ttl_consumes_only_its_own_pipeline_frame() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let mut src = BytesMut::from(
            &b"*3\r\n$6\r\nEXPIRE\r\n$1\r\nk\r\n$1\r\nx\r\n*1\r\n$4\r\nPING\r\n"[..],
        );

        assert!(matches!(
            codec.decode(&mut src).unwrap().unwrap(),
            Err(CommandValidationError::InvalidInteger)
        ));
        let request = codec.decode(&mut src).unwrap().unwrap().unwrap();
        assert_eq!(request.ranges(), &CommandRanges::Ping { message: None });
        assert!(src.is_empty());
    }

    #[test]
    fn command_errors_consume_one_frame_and_leave_the_next_request() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let mut src = BytesMut::from(&b"*2\r\n$3\r\nGET\r\n$-1\r\n*1\r\n$4\r\nPING\r\n"[..]);

        assert!(matches!(
            codec.decode(&mut src).unwrap().unwrap(),
            Err(CommandValidationError::Command(
                CommandError::InvalidArguments("get")
            ))
        ));
        let (_, command) = codec
            .decode(&mut src)
            .unwrap()
            .unwrap()
            .unwrap()
            .into_parts();
        assert_eq!(command, CommandRanges::Ping { message: None });
        assert!(src.is_empty());
    }

    #[test]
    fn malformed_commands_return_a_codec_error_without_consuming_input() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let wire = b"*2\r\n$3\r\nGET\r\n$1\r\nk\r!";
        let mut src = BytesMut::from(&wire[..]);

        assert!(matches!(codec.decode(&mut src), Err(CodecError::Parse(_))));
        assert_eq!(&src[..], wire);
    }

    #[test]
    fn an_over_limit_command_does_not_consume_the_receive_buffer() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(14).unwrap());
        let wire = b"*2\r\n$3\r\nGET\r\n$1\r\nk\r\n";
        let mut src = BytesMut::from(&wire[..]);

        assert!(matches!(
            codec.decode(&mut src),
            Err(CodecError::FrameTooLarge)
        ));
        assert_eq!(&src[..], wire);
    }

    #[test]
    fn command_ranges_preserve_delete_key_order_and_duplicates() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let mut src = BytesMut::from(
            &b"*4\r\n$3\r\nDEL\r\n$2\r\n\x00\xff\r\n$0\r\n\r\n$2\r\n\x00\xff\r\n"[..],
        );
        let (wire, command) = codec
            .decode(&mut src)
            .unwrap()
            .unwrap()
            .unwrap()
            .into_parts();
        let CommandRanges::Del { keys } = command else {
            panic!("expected DEL");
        };

        let payloads: Vec<_> = keys.into_iter().map(|range| &wire[range]).collect();
        assert_eq!(payloads, [b"\x00\xff".as_slice(), b"", b"\x00\xff"]);
    }
}
