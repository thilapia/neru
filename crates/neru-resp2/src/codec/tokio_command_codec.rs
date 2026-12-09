use super::{CodecError, CommandRequest, Decoder, Encoder};
use crate::{Command, CommandError, CommandRanges, Frame};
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
    type Item = Result<CommandRequest, CommandError>;
    type Error = CodecError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Self::Item>, Self::Error> {
        let Some((frame, used)) = self.decoder.peek(src)? else {
            return Ok(None);
        };

        let command = match Command::decode(&self.decoder, frame) {
            Ok(command) => command,
            Err(error) => {
                src.advance(used);
                return Ok(Some(Err(error)));
            }
        };
        let ranges = CommandRanges::from_command(command, &self.decoder, &src[..used]);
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
            px: Some(px),
        } = ranges
        else {
            panic!("expected SET with PX");
        };
        assert_eq!(wire.as_ptr(), frame_ptr);
        assert_eq!(&wire[key], b"\x00\xff");
        assert!(value.is_empty());
        assert_eq!(&wire[value.end..value.end + 2], b"\r\n");
        assert_eq!(&wire[px], b"50");
        assert_eq!(&src[..], b"*1\r\n$4\r\nPING\r\n");
    }

    #[test]
    fn command_errors_consume_one_frame_and_leave_the_next_request() {
        let mut codec = TokioCommandCodec::new(NonZeroUsize::new(128).unwrap());
        let mut src = BytesMut::from(&b"*2\r\n$3\r\nGET\r\n$-1\r\n*1\r\n$4\r\nPING\r\n"[..]);

        assert!(matches!(
            codec.decode(&mut src).unwrap().unwrap(),
            Err(CommandError::InvalidArguments("get"))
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
