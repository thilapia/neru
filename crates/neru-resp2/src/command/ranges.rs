use std::ops::Range;

use super::{Command, ConnectionCommand, GenericCommand, StringCommand};
use crate::codec::Decoder;

/// A command described by payload ranges relative to one complete wire frame.
#[derive(Debug, PartialEq, Eq)]
pub enum CommandRanges {
    /// Returns PONG or echoes a message.
    Ping {
        /// Optional echo payload.
        message: Option<Range<usize>>,
    },

    /// Reads the value for a key.
    Get {
        /// Binary lookup key.
        key: Range<usize>,
    },

    /// Stores a value with an optional millisecond TTL.
    Set {
        /// Binary storage key.
        key: Range<usize>,

        /// Value payload.
        value: Range<usize>,

        /// Decimal TTL argument supplied by PX, when present.
        px: Option<Range<usize>>,
    },

    /// Stores a value with a TTL in seconds.
    SetEx {
        /// Binary storage key.
        key: Range<usize>,

        /// Decimal TTL argument in seconds.
        seconds: Range<usize>,

        /// Value payload.
        value: Range<usize>,
    },

    /// Deletes keys in request order.
    Del {
        /// Binary keys, including any duplicates.
        keys: Vec<Range<usize>>,
    },

    /// Changes a key's expiration.
    Expire {
        /// Binary key whose expiration is changed.
        key: Range<usize>,

        /// Decimal TTL argument in seconds.
        seconds: Range<usize>,
    },

    /// Reads a key's remaining lifetime.
    Ttl {
        /// Binary key whose expiration is queried.
        key: Range<usize>,
    },
}

impl CommandRanges {
    /// Converts validated argument borrows into ranges within their source frame.
    pub(crate) fn from_command(command: Command<'_>, decoder: &Decoder, wire: &[u8]) -> Self {
        let range = |payload: &[u8]| {
            let start = payload
                .as_ptr()
                .addr()
                .checked_sub(wire.as_ptr().addr())
                .expect("command payload follows the start of its frame");
            let end = start
                .checked_add(payload.len())
                .filter(|&end| end <= wire.len())
                .expect("command payload is inside its frame");
            start..end
        };

        match command {
            Command::Connection(ConnectionCommand::Ping { message }) => Self::Ping {
                message: message.map(range),
            },
            Command::String(StringCommand::Get { key }) => Self::Get { key: range(key) },
            Command::String(StringCommand::Set { key, value, px }) => Self::Set {
                key: range(key),
                value: range(value),
                px: px.map(range),
            },
            Command::String(StringCommand::SetEx {
                key,
                seconds,
                value,
            }) => Self::SetEx {
                key: range(key),
                seconds: range(seconds),
                value: range(value),
            },
            Command::Generic(GenericCommand::Del { keys }) => Self::Del {
                keys: keys.iter(decoder).map(range).collect(),
            },
            Command::Generic(GenericCommand::Expire { key, seconds }) => Self::Expire {
                key: range(key),
                seconds: range(seconds),
            },
            Command::Generic(GenericCommand::Ttl { key }) => Self::Ttl { key: range(key) },
        }
    }
}
