use super::{CodecError, Decoder, Encoder};
use crate::Frame;
use bytes::{Bytes, BytesMut};
use std::num::NonZeroUsize;

/// Owns the wire bytes of one validated RESP2 request.
#[derive(Debug)]
pub struct Request(Bytes);

impl Request {
    /// Borrows a frame view from this request's wire bytes.
    pub fn frame<'a>(&'a self, decoder: &Decoder) -> Frame<'a> {
        let (frame, _) = decoder
            .parser
            .parse(&self.0)
            .expect("request bytes were validated during decoding")
            .expect("request contains a complete frame");

        frame
    }

    /// Returns the backing bytes for retaining argument subslices.
    pub fn bytes(&self) -> &Bytes {
        &self.0
    }
}

/// Adapts the RESP2 decoder and encoder to Tokio's framing traits.
pub struct TokioCodec {
    /// Decoder used to validate and inspect requests.
    decoder: Decoder,
}

impl TokioCodec {
    pub fn new(max_frame_len: NonZeroUsize) -> Self {
        Self {
            decoder: Decoder::new(max_frame_len),
        }
    }

    pub fn decoder(&self) -> &Decoder {
        &self.decoder
    }
}

impl tokio_util::codec::Decoder for TokioCodec {
    type Item = Request;
    type Error = CodecError;

    fn decode(&mut self, src: &mut BytesMut) -> Result<Option<Request>, CodecError> {
        let Some((_, used)) = self.decoder.peek(src)? else {
            return Ok(None);
        };

        Ok(Some(Request(src.split_to(used).freeze())))
    }
}

impl<'a> tokio_util::codec::Encoder<Frame<'a>> for TokioCodec {
    type Error = CodecError;

    fn encode(&mut self, frame: Frame<'a>, dst: &mut BytesMut) -> Result<(), CodecError> {
        Encoder.encode(frame, dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio_util::codec::{Decoder as _, Encoder as _};

    #[test]
    fn decode_owns_one_frame_and_preserves_the_pipeline() {
        let mut codec = TokioCodec::new(NonZeroUsize::new(64).unwrap());
        let mut src = BytesMut::from(&b"$2\r\n\x00"[..]);

        assert!(codec.decode(&mut src).unwrap().is_none());
        assert_eq!(&src[..], b"$2\r\n\x00");

        src.extend_from_slice(b"\xff\r\n:7\r\n");
        let payload_ptr = src[4..].as_ptr();

        let request = codec.decode(&mut src).unwrap().unwrap();
        let Frame::BulkString(Some(payload)) = request.frame(codec.decoder()) else {
            panic!("expected a bulk string");
        };

        assert_eq!(payload, b"\x00\xff");
        assert_eq!(payload.as_ptr(), payload_ptr);
        assert_eq!(&src[..], b":7\r\n");

        let next = codec.decode(&mut src).unwrap().unwrap();
        assert!(matches!(next.frame(codec.decoder()), Frame::Integer(7)));
        assert!(src.is_empty());
    }

    #[test]
    fn encode_appends_to_buffered_replies() {
        let mut codec = TokioCodec::new(NonZeroUsize::new(64).unwrap());
        let mut dst = BytesMut::from(&b"+OK\r\n"[..]);

        codec
            .encode(Frame::BulkString(Some(b"\x00\xff")), &mut dst)
            .unwrap();

        assert_eq!(&dst[..], b"+OK\r\n$2\r\n\x00\xff\r\n");
    }
}
