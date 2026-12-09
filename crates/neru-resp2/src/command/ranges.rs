mod expire_condition;
mod options;
mod set_condition;
mod set_expiry;
mod time_unit;
mod validation_error;

pub use expire_condition::ExpireCondition;
pub use set_condition::SetCondition;
pub use set_expiry::SetExpiry;
pub use time_unit::TimeUnit;
pub use validation_error::CommandValidationError;

use super::{
    Command, CommandError, ConnectionCommand, GenericCommand, StringCommand, command_args,
};
use crate::{Frame, codec::Decoder};
use std::{ops::Range, time::Duration};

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

    /// Stores a value with optional expiration and write modifiers.
    Set {
        /// Binary storage key.
        key: Range<usize>,

        /// Value payload.
        value: Range<usize>,

        /// Expiration to apply when the write succeeds.
        expiry: SetExpiry,

        /// Condition to evaluate against the current key.
        condition: SetCondition,

        /// Whether the caller requests the previous value.
        return_previous: bool,
    },

    /// Stores a value with a TTL in seconds.
    SetEx {
        /// Binary storage key.
        key: Range<usize>,

        /// Validated relative lifetime.
        ttl: Duration,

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

        /// Validated relative lifetime. Zero requests immediate expiration.
        ttl: Duration,

        /// Unit from the command name, for command-specific error replies.
        unit: TimeUnit,

        /// Condition to evaluate before changing the expiration.
        condition: ExpireCondition,
    },

    /// Reads a key's remaining lifetime.
    Ttl {
        /// Binary key whose expiration is queried.
        key: Range<usize>,

        /// Unit to use when returning the remaining lifetime.
        unit: TimeUnit,
    },
}

impl CommandRanges {
    /// Decodes a validated frame into payload ranges and typed expiration arguments.
    pub(crate) fn decode(
        decoder: &Decoder,
        frame: Frame<'_>,
        wire: &[u8],
    ) -> Result<Self, CommandValidationError> {
        let (name, mut args) = command_args(decoder, frame)?;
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

        if name.eq_ignore_ascii_case(b"SET") {
            let (Some(Frame::BulkString(Some(key))), Some(Frame::BulkString(Some(value)))) =
                (args.next(), args.next())
            else {
                return Err(CommandError::InvalidArguments("set").into());
            };
            let (condition, return_previous, expiry) = options::set_options(args)?;
            return Ok(Self::Set {
                key: range(key),
                value: range(value),
                expiry,
                condition,
                return_previous,
            });
        }

        let expire_unit = if name.eq_ignore_ascii_case(b"EXPIRE") {
            Some(("expire", TimeUnit::Seconds))
        } else if name.eq_ignore_ascii_case(b"PEXPIRE") {
            Some(("pexpire", TimeUnit::Milliseconds))
        } else {
            None
        };
        if let Some((command, unit)) = expire_unit {
            let (Some(Frame::BulkString(Some(key))), Some(Frame::BulkString(Some(amount)))) =
                (args.next(), args.next())
            else {
                return Err(CommandError::InvalidArguments(command).into());
            };
            let condition = options::expire_condition(args, command)?;
            let ttl = options::expire_duration(amount, unit, command)?;
            return Ok(Self::Expire {
                key: range(key),
                ttl,
                unit,
                condition,
            });
        }

        if name.eq_ignore_ascii_case(b"PTTL") {
            return match (args.next(), args.next()) {
                (Some(Frame::BulkString(Some(key))), None) => Ok(Self::Ttl {
                    key: range(key),
                    unit: TimeUnit::Milliseconds,
                }),
                _ => Err(CommandError::InvalidArguments("pttl").into()),
            };
        }

        Ok(match Command::decode_arguments(name, args)? {
            Command::Connection(ConnectionCommand::Ping { message }) => Self::Ping {
                message: message.map(range),
            },
            Command::String(StringCommand::Get { key }) => Self::Get { key: range(key) },
            Command::String(StringCommand::SetEx {
                key,
                seconds,
                value,
            }) => Self::SetEx {
                key: range(key),
                ttl: options::positive_expiration(seconds, TimeUnit::Seconds, "setex")?,
                value: range(value),
            },
            Command::Generic(GenericCommand::Del { keys }) => Self::Del {
                keys: keys.iter(decoder).map(range).collect(),
            },
            Command::Generic(GenericCommand::Ttl { key }) => Self::Ttl {
                key: range(key),
                unit: TimeUnit::Seconds,
            },
            Command::Generic(GenericCommand::Expire { .. })
            | Command::String(StringCommand::Set { .. }) => {
                unreachable!("SET and EXPIRE are decoded above")
            }
        })
    }
}
