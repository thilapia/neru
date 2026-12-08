use super::CommandError;
use crate::{
    Array, Frame,
    codec::{ArrayChildren, Decoder},
};

/// Commands that operate on keys regardless of value type.
#[derive(Debug, PartialEq, Eq)]
pub enum GenericCommand<'a> {
    /// Deletes one or more keys.
    Del {
        /// The validated keys in request order.
        keys: Keys<'a>,
    },

    /// Sets a key's expiry in seconds.
    Expire {
        /// The key whose expiry is changed.
        key: &'a [u8],

        /// The borrowed seconds argument.
        seconds: &'a [u8],
    },

    /// Reads a key's remaining lifetime.
    Ttl {
        /// The key whose expiry is queried.
        key: &'a [u8],
    },
}

/// A nonempty list of validated bulk keys borrowed from a request.
#[derive(Debug, PartialEq, Eq)]
pub struct Keys<'a> {
    /// Encoded bulk strings containing the keys.
    encoded: &'a [u8],

    /// Number of encoded keys.
    count: usize,
}

impl<'a> Keys<'a> {
    /// Visits borrowed keys in request order, including duplicates.
    pub fn iter<'decoder>(
        &self,
        decoder: &'decoder Decoder,
    ) -> impl Iterator<Item = &'a [u8]> + use<'a, 'decoder> {
        decoder
            .children(Array::new(self.encoded, self.count))
            .map(|frame| {
                let Frame::BulkString(Some(key)) = frame else {
                    unreachable!("DEL keys were validated during command decoding");
                };
                key
            })
    }
}

impl<'a> GenericCommand<'a> {
    /// Validates every `DEL` key before returning a borrowed list.
    pub(super) fn del(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        let (encoded, count) = args.remaining_parts();
        if count == 0 || !args.all(|arg| matches!(arg, Frame::BulkString(Some(_)))) {
            return Err(CommandError::InvalidArguments("del"));
        }

        Ok(Self::Del {
            keys: Keys { encoded, count },
        })
    }

    /// Decodes `EXPIRE` with a key and a seconds argument.
    pub(super) fn expire(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match (args.next(), args.next(), args.next()) {
            (Some(Frame::BulkString(Some(key))), Some(Frame::BulkString(Some(seconds))), None) => {
                Ok(Self::Expire { key, seconds })
            }
            _ => Err(CommandError::InvalidArguments("expire")),
        }
    }

    /// Decodes `TTL` with exactly one key.
    pub(super) fn ttl(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match (args.next(), args.next()) {
            (Some(Frame::BulkString(Some(key))), None) => Ok(Self::Ttl { key }),
            _ => Err(CommandError::InvalidArguments("ttl")),
        }
    }
}
