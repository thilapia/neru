mod connection;
mod error;
mod generic;
#[cfg(feature = "tokio-codec")]
mod ranges;
mod string;

pub use connection::ConnectionCommand;
pub use error::CommandError;
pub use generic::{GenericCommand, Keys};
#[cfg(feature = "tokio-codec")]
pub use ranges::{
    CommandRanges, CommandValidationError, ExpireCondition, SetCondition, SetExpiry, TimeUnit,
};
pub use string::StringCommand;

use crate::Frame;
use crate::codec::{ArrayChildren, Decoder};

/// A command whose arguments borrow from the request bytes.
#[derive(Debug, PartialEq, Eq)]
pub enum Command<'a> {
    /// A connection command.
    Connection(ConnectionCommand<'a>),

    /// A generic key command.
    Generic(GenericCommand<'a>),

    /// A string command.
    String(StringCommand<'a>),
}

impl<'a> Command<'a> {
    /// Decodes a supported command from a validated RESP2 frame.
    pub fn decode(decoder: &Decoder, frame: Frame<'a>) -> Result<Self, CommandError> {
        let (name, args) = command_args(decoder, frame)?;
        Self::decode_arguments(name, args)
    }

    /// Decodes the borrowed command after its name has been read.
    fn decode_arguments(name: &[u8], args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match name {
            name if name.eq_ignore_ascii_case(b"PING") => {
                ConnectionCommand::ping(args).map(Self::Connection)
            }
            name if name.eq_ignore_ascii_case(b"DEL") => {
                GenericCommand::del(args).map(Self::Generic)
            }
            name if name.eq_ignore_ascii_case(b"EXPIRE") => {
                GenericCommand::expire(args).map(Self::Generic)
            }
            name if name.eq_ignore_ascii_case(b"TTL") => {
                GenericCommand::ttl(args).map(Self::Generic)
            }
            name if name.eq_ignore_ascii_case(b"GET") => StringCommand::get(args).map(Self::String),
            name if name.eq_ignore_ascii_case(b"SET") => StringCommand::set(args).map(Self::String),
            name if name.eq_ignore_ascii_case(b"SETEX") => {
                StringCommand::setex(args).map(Self::String)
            }
            _ => Err(CommandError::UnknownCommand),
        }
    }
}

/// Reads the command name and returns the cursor over its remaining arguments.
fn command_args<'decoder, 'input>(
    decoder: &'decoder Decoder,
    frame: Frame<'input>,
) -> Result<(&'input [u8], ArrayChildren<'decoder, 'input>), CommandError> {
    let Frame::Array(Some(array)) = frame else {
        return Err(CommandError::ExpectedArray);
    };
    let mut args = decoder.children(array);
    let Some(Frame::BulkString(Some(name))) = args.next() else {
        return Err(CommandError::ExpectedCommandName);
    };
    Ok((name, args))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroUsize;

    #[test]
    fn decodes_the_original_servers_command_forms() {
        let decoder = Decoder::new(NonZeroUsize::new(128).unwrap());

        for input in [
            b"*1\r\n$4\r\nPING\r\n".as_slice(),
            b"*2\r\n$4\r\nPING\r\n$0\r\n\r\n",
            b"*2\r\n$3\r\nGET\r\n$1\r\nk\r\n",
            b"*3\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n",
            b"*5\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n$2\r\npX\r\n$2\r\n50\r\n",
            b"*4\r\n$5\r\nSETEX\r\n$1\r\nk\r\n$1\r\n1\r\n$1\r\nv\r\n",
            b"*3\r\n$3\r\nDEL\r\n$1\r\nk\r\n$1\r\nk\r\n",
            b"*3\r\n$6\r\nEXPIRE\r\n$1\r\nk\r\n$2\r\n-1\r\n",
            b"*2\r\n$3\r\nTTL\r\n$1\r\nk\r\n",
        ] {
            let (frame, _) = decoder.peek(input).unwrap().unwrap();
            assert!(Command::decode(&decoder, frame).is_ok(), "{input:?}");
        }
    }

    #[test]
    fn del_preserves_key_order_and_borrows_binary_keys() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());
        let input = b"*4\r\n$3\r\nDEL\r\n$2\r\n\x00\xff\r\n$0\r\n\r\n$2\r\n\x00\xff\r\n";
        let (frame, _) = decoder.peek(input).unwrap().unwrap();
        let Command::Generic(GenericCommand::Del { keys }) =
            Command::decode(&decoder, frame).unwrap()
        else {
            panic!("expected DEL");
        };

        let mut keys = keys.iter(&decoder);
        let first = keys.next().unwrap();
        assert_eq!(first, b"\x00\xff");
        assert_eq!(first.as_ptr(), input[17..].as_ptr());
        assert_eq!(keys.next(), Some(b"".as_slice()));
        assert_eq!(keys.next(), Some(b"\x00\xff".as_slice()));
        assert!(keys.next().is_none());
    }

    #[test]
    fn rejects_command_forms_the_original_server_does_not_support() {
        let decoder = Decoder::new(NonZeroUsize::new(128).unwrap());
        let decode = |input: &'static [u8]| {
            let (frame, _) = decoder.peek(input).unwrap().unwrap();
            Command::decode(&decoder, frame)
        };

        assert!(matches!(
            decode(b"*4\r\n$3\r\nSET\r\n$1\r\nk\r\n$1\r\nv\r\n$2\r\nNX\r\n"),
            Err(CommandError::Syntax)
        ));
        for input in [
            b"*1\r\n$3\r\nDEL\r\n".as_slice(),
            b"*3\r\n$3\r\nDEL\r\n$1\r\nk\r\n:1\r\n",
            b"*4\r\n$6\r\nEXPIRE\r\n$1\r\nk\r\n$1\r\n1\r\n$2\r\nNX\r\n",
            b"*2\r\n$4\r\nPING\r\n$-1\r\n",
        ] {
            assert!(matches!(
                decode(input),
                Err(CommandError::InvalidArguments(_))
            ));
        }
        assert!(matches!(
            decode(b"*1\r\n$4\r\nECHO\r\n"),
            Err(CommandError::UnknownCommand)
        ));
    }

    #[test]
    fn decode_set_borrows_binary_key_and_value() {
        let decoder = Decoder::new(NonZeroUsize::new(64).unwrap());
        let input = b"*3\r\n$3\r\nsEt\r\n$2\r\n\x00\xff\r\n$3\r\na\r\n\r\n";
        let (frame, _) = decoder.peek(input).unwrap().unwrap();

        let Command::String(StringCommand::Set {
            key,
            value,
            px: None,
        }) = Command::decode(&decoder, frame).unwrap()
        else {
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
            Command::String(StringCommand::Get { key: b"" })
        );

        for input in [
            b"*2\r\n$3\r\nGET\r\n$-1\r\n".as_slice(),
            b"*3\r\n$3\r\nGET\r\n$1\r\nk\r\n$1\r\nx\r\n",
        ] {
            let (frame, _) = decoder.peek(input).unwrap().unwrap();
            assert!(matches!(
                Command::decode(&decoder, frame),
                Err(CommandError::InvalidArguments("get"))
            ));
        }
    }
}
