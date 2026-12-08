use super::CommandError;
use crate::{Frame, codec::ArrayChildren};

/// Commands that operate on the client connection.
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectionCommand<'a> {
    /// Checks liveness or echoes a message.
    Ping {
        /// The optional binary message.
        message: Option<&'a [u8]>,
    },
}

impl<'a> ConnectionCommand<'a> {
    /// Decodes `PING` with an optional message.
    pub(super) fn ping(mut args: ArrayChildren<'_, 'a>) -> Result<Self, CommandError> {
        match args.next() {
            None => Ok(Self::Ping { message: None }),
            Some(Frame::BulkString(Some(message))) if args.next().is_none() => Ok(Self::Ping {
                message: Some(message),
            }),
            _ => Err(CommandError::InvalidArguments("ping")),
        }
    }
}
