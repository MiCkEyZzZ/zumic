//! ZSP frame decoding errors.

use thiserror::Error;

/// Errors raised while decoding ZSP frames.
#[derive(Debug, Error)]
pub enum ZspDecodeError {
    /// Invalid decoder state.
    #[error("Invalid decoder state: {0}")]
    InvalidState(String),

    /// Invalid data.
    #[error("Invalid data: {0}")]
    InvalidData(String),

    /// Unexpected end of input.
    #[error("Unexpected EOF: {0}")]
    UnexpectedEof(String),

    /// Invalid UTF-8 encoding.
    #[error("Invalid UTF-8 encoding: {0}")]
    InvalidUtf8(String),

    /// Invalid integer.
    #[error("Invalid integer: {0}")]
    InvalidInteger(String),

    /// Maximum array depth exceeded.
    #[error("Maximum array depth exceeded: {0}")]
    MaxArrayDepthExceeded(String),

    /// Invalid frame type.
    #[error("Invalid frame type: {0}")]
    InvalidFrameType(String),

    /// Size limit exceeded.
    #[error("Size limit exceeded for {data_type}: {current} > {max}")]
    SizeLimit {
        /// Current size.
        current: usize,
        /// Maximum allowed size.
        max: usize,
        /// Name of the limited data type.
        data_type: String,
    },

    /// Data corruption at a specific position.
    #[error("Data corruption at position {position}: expected {expected}, found {found}")]
    Corruption {
        /// Byte position of the corruption.
        position: usize,
        /// Expected data.
        expected: String,
        /// Data found instead.
        found: String,
    },

    /// Invalid float format.
    #[error("Invalid float format: {0}")]
    InvalidFloat(String),

    /// Invalid boolean format.
    #[error("Invalid boolean format: {0}")]
    InvalidBoolean(String),

    /// Depth limit exceeded.
    #[error("Depth limit exceeded: {current} > {max}")]
    DepthLimit {
        /// Current depth.
        current: usize,
        /// Maximum allowed depth.
        max: usize,
    },
}
