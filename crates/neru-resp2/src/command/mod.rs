use crate::Frame;
use crate::codec::Decoder;
use crate::command::error::CommandError;

mod error;

/// A command whose arguments borrow from the request bytes.
#[derive(Debug, PartialEq, Eq)]
pub enum Command<'a> {
    /// Reads the value for a key.
    Get {
        /// The binary lookup key.
        key: &'a [u8],
    },

    /// Stores a value under a key.
    Set {
        /// The binary storage key.
        key: &'a [u8],

        /// The binary value to store.
        value: &'a [u8],
    },
}

impl<'a> Command<'a> {
    pub fn decode(decoder: &Decoder, frame: Frame<'a>) -> Result<Self, CommandError> {
        let Frame::Array(Some(array)) = frame else {
            return Err(CommandError::ExpectedArray);
        };

        let mut args = decoder.children(array);
        let Some(Frame::BulkString(Some(name))) = args.next() else {
            return Err(CommandError::ExpectedCommandName);
        };

        if name.eq_ignore_ascii_case(b"GET") {
            return match (args.next(), args.next()) {
                (Some(Frame::BulkString(Some(key))), None) => Ok(Command::Get { key }),
                _ => Err(CommandError::InvalidArguments),
            };
        }

        if name.eq_ignore_ascii_case(b"SET") {
            return match (args.next(), args.next(), args.next()) {
                (
                    Some(Frame::BulkString(Some(key))),
                    Some(Frame::BulkString(Some(value))),
                    None,
                ) => Ok(Command::Set { key, value }),
                _ => Err(CommandError::InvalidArguments),
            };
        }

        Err(CommandError::UnknownCommand)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroUsize;

    #[test]
    fn decode_set_borrows_binary_key_and_value() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());
        let input = b"*3\r\n$3\r\nsEt\r\n$2\r\n\x00\xff\r\n$3\r\na\r\n\r\n";
        let (frame, _) = decoder.peek(input).unwrap().unwrap();

        let Command::Set { key, value } = Command::decode(&decoder, frame).unwrap() else {
            panic!("expected SET");
        };

        assert_eq!(key, b"\x00\xff");
        assert_eq!(value, b"a\r\n");
        assert_eq!(key.as_ptr(), input[17..].as_ptr());
        assert_eq!(value.as_ptr(), input[25..].as_ptr());
    }

    #[test]
    fn decode_get_accepts_empty_keys_and_rejects_null_or_extra_arguments() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());

        let (frame, _) = decoder
            .peek(b"*2\r\n$3\r\nGET\r\n$0\r\n\r\n")
            .unwrap()
            .unwrap();
        assert_eq!(
            Command::decode(&decoder, frame).unwrap(),
            Command::Get { key: b"" }
        );

        for input in [
            b"*2\r\n$3\r\nGET\r\n$-1\r\n".as_slice(),
            b"*3\r\n$3\r\nGET\r\n$1\r\nk\r\n$1\r\nx\r\n",
        ] {
            let (frame, _) = decoder.peek(input).unwrap().unwrap();
            assert!(matches!(
                Command::decode(&decoder, frame),
                Err(CommandError::InvalidArguments)
            ));
        }
    }
}
