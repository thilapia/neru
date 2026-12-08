use crate::ParseError;
use thiserror::Error;

/// Errors from RESP2 decoding, encoding, or transport I/O.
#[derive(Debug, Error)]
pub enum CodecError {
    /// Malformed RESP2 input.
    #[error(transparent)]
    Parse(
        /// The parser error.
        #[from]
        ParseError,
    ),

    /// A transport I/O operation failed.
    #[error(transparent)]
    Io(
        /// The underlying I/O error.
        #[from]
        std::io::Error,
    ),

    /// A frame exceeds the configured wire-size limit.
    #[error("RESP frame exceed the configured size limit")]
    FrameTooLarge,

    /// An outgoing simple string or error contains a line break.
    #[error("RESP line contains CR or LF")]
    InvalidLine,
}
