mod expiration;
mod set;
mod setex;

use neru_resp2::codec::Decoder;
use neru_resp2::{Command, CommandError, ConnectionCommand, Frame, GenericCommand, StringCommand};
use neru_store::{Entry, Store};
use std::borrow::Cow;

/// A scalar reply that can borrow an echo or hold a store entry until encoding.
pub(super) enum Reply<'a> {
    SimpleString(&'static [u8]),
    Error(Cow<'static, str>),
    Integer(i64),
    Null,
    Echo(&'a [u8]),
    Value(Entry),
}

impl Reply<'_> {
    /// Borrows a RESP2 view of the reply for the encoder.
    pub(super) fn frame(&self) -> Frame<'_> {
        match self {
            Self::SimpleString(value) => Frame::SimpleString(value),
            Self::Error(message) => Frame::Error(message.as_bytes()),
            Self::Integer(value) => Frame::Integer(*value),
            Self::Null => Frame::BulkString(None),
            Self::Echo(message) => Frame::BulkString(Some(message)),
            Self::Value(entry) => Frame::BulkString(Some(entry.value().as_ref())),
        }
    }
}

pub(super) fn execute<'a>(store: &Store, decoder: &Decoder, frame: Frame<'a>) -> Reply<'a> {
    match Command::decode(decoder, frame) {
        Ok(Command::Connection(ConnectionCommand::Ping { message })) => {
            message.map_or(Reply::SimpleString(b"PONG"), Reply::Echo)
        }
        Ok(Command::String(StringCommand::Get { key })) => {
            store.get(key).map_or(Reply::Null, Reply::Value)
        }
        Ok(Command::String(StringCommand::Set { key, value, px })) => {
            set::execute(store, key, value, px)
        }
        Ok(Command::String(StringCommand::SetEx {
            key,
            seconds,
            value,
        })) => setex::execute(store, key, seconds, value),
        Ok(Command::Generic(GenericCommand::Del { keys })) => {
            let deleted = keys.iter(decoder).filter(|key| store.del(key)).count();
            Reply::Integer(deleted as i64)
        }
        Ok(Command::Generic(GenericCommand::Expire { key, seconds })) => {
            expiration::expire(store, key, seconds)
        }
        Ok(Command::Generic(GenericCommand::Ttl { key })) => expiration::ttl(store, key),
        Err(error) => Reply::Error(match error {
            CommandError::ExpectedArray => "ERR expected an array of bulk strings".into(),
            CommandError::ExpectedCommandName => "ERR expected a command name".into(),
            CommandError::UnknownCommand => "ERR unknown command".into(),
            CommandError::Syntax => "ERR syntax error".into(),
            CommandError::InvalidArguments("set") => "ERR expected SET key value".into(),
            CommandError::InvalidArguments(_) => format!("ERR {error}").into(),
        }),
    }
}

#[cfg(test)]
fn request(store: &Store, parts: &[&[u8]]) -> Vec<u8> {
    use neru_resp2::codec::Encoder;
    use std::{io::Write, num::NonZeroUsize};

    let mut wire = Vec::new();
    write!(wire, "*{}\r\n", parts.len()).unwrap();
    for part in parts {
        Encoder
            .write_frame(Frame::BulkString(Some(part)), &mut wire)
            .unwrap();
    }
    let decoder = Decoder::new(NonZeroUsize::new(wire.len()).unwrap());
    let (frame, _) = decoder.peek(&wire).unwrap().unwrap();
    let mut output = Vec::new();
    Encoder
        .write_frame(execute(store, &decoder, frame).frame(), &mut output)
        .unwrap();
    output
}

fn parse_integer(bytes: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(bytes).ok()?;
    let digits = text.strip_prefix('-').unwrap_or(text);
    if text != "0" && (text.starts_with('+') || digits.starts_with('0')) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::{NonZeroU64, NonZeroUsize};

    #[test]
    fn expire_and_ttl_handle_live_expired_and_missing_keys() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(16).unwrap());
        let key = b"k\x00\xff";
        store.set(key, Entry::new([7u8], 0)).unwrap();
        store.set("expired", Entry::new([8u8], 1)).unwrap();

        assert_eq!(request(&store, &[b"TTL", key]), b":-1\r\n".as_slice());
        assert_eq!(
            request(&store, &[b"TTL", b"missing"]),
            b":-2\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"TTL", b"expired"]),
            b":-2\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"eXPiRe", key, b"60"]),
            b":1\r\n".as_slice()
        );
        assert_eq!(request(&store, &[b"TTL", key]), b":60\r\n".as_slice());
        assert_eq!(
            request(&store, &[b"EXPIRE", key, b"30"]),
            b":1\r\n".as_slice()
        );
        assert_eq!(request(&store, &[b"ttl", key]), b":30\r\n".as_slice());
        assert_eq!(
            request(&store, &[b"GET", key]),
            b"$1\r\n\x07\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"EXPIRE", b"expired", b"60"]),
            b":0\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"EXPIRE", b"missing", b"60"]),
            b":0\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"EXPIRE", key, b"0"]),
            b":1\r\n".as_slice()
        );
        assert_eq!(request(&store, &[b"TTL", key]), b":-2\r\n".as_slice());

        store.set(key, Entry::new([7u8], 0)).unwrap();
        assert_eq!(
            request(&store, &[b"EXPIRE", key, b"-1"]),
            b":1\r\n".as_slice()
        );
        assert!(store.get(key).is_none());
    }

    #[test]
    fn expire_rejects_invalid_seconds_without_changing_the_key() {
        let store = Store::new(NonZeroUsize::MIN, NonZeroU64::new(16).unwrap());
        store.set("k", Entry::new([7u8], 0)).unwrap();
        for seconds in [b"1.5".as_slice(), b"+1", b"9223372036854775808"] {
            assert_eq!(
                request(&store, &[b"EXPIRE", b"k", seconds]),
                b"-ERR value is not an integer or out of range\r\n".as_slice(),
            );
        }
        for seconds in [
            b"9223372036854776".as_slice(),
            b"-9223372036854776",
            b"9223372036854775",
        ] {
            assert_eq!(
                request(&store, &[b"EXPIRE", b"k", seconds]),
                b"-ERR invalid expire time in 'expire' command\r\n".as_slice(),
            );
        }
        assert_eq!(
            request(&store, &[b"EXPIRE", b"k"]),
            b"-ERR wrong number or type of arguments for 'expire' command\r\n".as_slice()
        );
        assert_eq!(
            request(&store, &[b"TTL"]),
            b"-ERR wrong number or type of arguments for 'ttl' command\r\n".as_slice()
        );
        assert_eq!(request(&store, &[b"TTL", b"k"]), b":-1\r\n".as_slice());
    }
}
