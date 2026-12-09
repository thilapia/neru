use crate::CommandError;
use thiserror::Error;

/// Rejection of an invalid command in a complete RESP2 request frame.
#[derive(Debug, Error)]
pub enum CommandValidationError {
    #[error(transparent)]
    Command(#[from] CommandError),

    #[error("value is not an integer or out of range")]
    InvalidInteger,

    #[error("invalid expire time in '{0}' command")]
    InvalidExpiration(&'static str),

    #[error("incompatible options for '{0}' command")]
    IncompatibleOptions(&'static str),
}
