use thiserror::Error;

#[derive(Debug, Error)]
pub enum ParseError {
    #[error("the protocol line has an incorrect line terminator")]
    InvalidTerminator,
}
