use super::CommandError;
use crate::{Frame, codec::ArrayChildren};

/// Commands that read or write string values.
#[derive(Debug, PartialEq, Eq)]
pub enum StringCommand<'a> {
    /// Reads the value for a key.
    Get {
        /// The binary lookup key.
        key: &'a [u8],
    },

    /// Stores a string with an optional millisecond expiry.
    Set {
        /// The binary storage key.
        key: &'a [u8],

        /// The binary value to store.
        value: &'a [u8],

        /// The borrowed millisecond argument from `PX`, when supplied.
        px: Option<&'a [u8]>,
    },

    /// Stores a string with an expiry in seconds.
    SetEx {
        /// The binary storage key.
        key: &'a [u8],

        /// The borrowed seconds argument.
        seconds: &'a [u8],

        /// The binary value to store.
        value: &'a [u8],
    },
}

impl<'a> StringCommand<'a> {
    /// Decodes `GET` with exactly one key.
    pub(super) fn get(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match (args.next(), args.next()) {
            (Some(Frame::BulkString(Some(key))), None) => Ok(Self::Get { key }),
            _ => Err(CommandError::InvalidArguments("get")),
        }
    }

    /// Decodes plain `SET` or `SET` with a single `PX` option.
    pub(super) fn set(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        let (Some(Frame::BulkString(Some(key))), Some(Frame::BulkString(Some(value)))) =
            (args.next(), args.next())
        else {
            return Err(CommandError::InvalidArguments("set"));
        };

        let px = match args.next() {
            None => None,
            Some(Frame::BulkString(Some(option))) if option.eq_ignore_ascii_case(b"PX") => {
                match (args.next(), args.next()) {
                    (Some(Frame::BulkString(Some(milliseconds))), None) => Some(milliseconds),
                    _ => return Err(CommandError::Syntax),
                }
            }
            _ => return Err(CommandError::Syntax),
        };

        Ok(Self::Set { key, value, px })
    }

    /// Decodes `SETEX key seconds value`.
    pub(super) fn setex(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match (args.next(), args.next(), args.next(), args.next()) {
            (
                Some(Frame::BulkString(Some(key))),
                Some(Frame::BulkString(Some(seconds))),
                Some(Frame::BulkString(Some(value))),
                None,
            ) => Ok(Self::SetEx {
                key,
                seconds,
                value,
            }),
            _ => Err(CommandError::InvalidArguments("setex")),
        }
    }
}
