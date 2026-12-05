//! Networking errors.

use thiserror::Error;

use crate::{ParseError, ZspDecodeError, ZspEncodeError};

/// Errors raised by the networking layer.
#[derive(Debug, Error)]
pub enum NetworkError {
    /// Command parsing failed.
    #[error("Parse error: {0}")]
    Parse(#[from] ParseError),

    /// Frame decoding failed.
    #[error("Decode error: {0}")]
    Decode(#[from] ZspDecodeError),

    /// Frame encoding failed.
    #[error("Encode error: {0}")]
    Encode(#[from] ZspEncodeError),
}
