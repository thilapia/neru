use crate::Frame;
use crate::codec::CodecError;
use bytes::{BufMut, BytesMut};
use std::io::Write;

/// Serializes borrowed RESP2 frames.
pub struct Encoder;

impl Encoder {
    /// Writes a RESP2 frame to `out`.
    pub fn write_frame(&self, frame: Frame<'_>, out: &mut impl Write) -> Result<(), CodecError> {
        match frame {
            Frame::Integer(value) => write!(out, ":{value}\r\n")?,
            Frame::SimpleString(value) => Self::write_line(out, b'+', value)?,
            Frame::BulkString(None) => out.write_all(b"$-1\r\n")?,
            Frame::BulkString(Some(value)) => {
                write!(out, "${}\r\n", value.len())?;
                out.write_all(value)?;
                out.write_all(b"\r\n")?;
            }
            Frame::Array(None) => out.write_all(b"*-1\r\n")?,
            Frame::Array(Some(value)) => {
                let (children, count) = value.into_parts();
                write!(out, "*{count}\r\n")?;
                out.write_all(children)?;
            }
            Frame::Error(value) => Self::write_line(out, b'-', value)?,
        }

        Ok(())
    }

    /// Appends one RESP2 frame to an existing write buffer.
    pub fn encode(&self, frame: Frame<'_>, dst: &mut BytesMut) -> Result<(), CodecError> {
        self.write_frame(frame, &mut dst.writer())
    }

    /// Validates and writes a simple string or error line.
    fn write_line(out: &mut impl Write, marker: u8, line: &[u8]) -> Result<(), CodecError> {
        if line.iter().any(|&byte| matches!(byte, b'\r' | b'\n')) {
            return Err(CodecError::InvalidLine);
        }

        out.write_all(&[marker])?;
        out.write_all(line)?;
        out.write_all(b"\r\n")?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Array;

    #[test]
    fn encodes_binary_empty_and_null_bulk_strings() {
        let mut dst = BytesMut::new();

        Encoder
            .encode(Frame::BulkString(Some(b"a\r\n\0")), &mut dst)
            .unwrap();
        Encoder
            .encode(Frame::BulkString(Some(b"")), &mut dst)
            .unwrap();
        Encoder.encode(Frame::BulkString(None), &mut dst).unwrap();

        assert_eq!(&dst[..], b"$4\r\na\r\n\0\r\n$0\r\n\r\n$-1\r\n");
    }

    #[test]
    fn invalid_line_leaves_buffered_replies_intact() {
        let mut dst = BytesMut::from(&b"+OK\r\n"[..]);

        assert!(matches!(
            Encoder.encode(Frame::Error(b"ERR bad\r\nline"), &mut dst),
            Err(CodecError::InvalidLine)
        ));
        assert_eq!(&dst[..], b"+OK\r\n");
    }

    #[test]
    fn encodes_line_markers_and_signed_integer_limits() {
        let mut dst = BytesMut::new();

        for frame in [
            Frame::SimpleString(b"OK"),
            Frame::Error(b"ERR bad command"),
            Frame::Integer(i64::MIN),
            Frame::Integer(i64::MAX),
        ] {
            Encoder.encode(frame, &mut dst).unwrap();
        }

        assert_eq!(
            &dst[..],
            b"+OK\r\n-ERR bad command\r\n:-9223372036854775808\r\n:9223372036854775807\r\n"
        );
    }

    #[test]
    fn encodes_nested_empty_and_null_arrays() {
        let mut dst = BytesMut::new();

        for array in [
            Some(Array::new(b":7\r\n*1\r\n$1\r\nx\r\n", 2)),
            Some(Array::new(b"", 0)),
            None,
        ] {
            Encoder.encode(Frame::Array(array), &mut dst).unwrap();
        }

        assert_eq!(&dst[..], b"*2\r\n:7\r\n*1\r\n$1\r\nx\r\n*0\r\n*-1\r\n");
    }

    #[test]
    fn write_frame_reports_an_io_error_when_the_destination_fills() {
        let mut storage = [0; 5];
        let mut dst = &mut storage[..];

        let error = Encoder
            .write_frame(Frame::BulkString(Some(b"ab")), &mut dst)
            .unwrap_err();

        assert!(matches!(
            error,
            CodecError::Io(error) if error.kind() == std::io::ErrorKind::WriteZero
        ));
        assert_eq!(&storage, b"$2\r\na");
    }
}
