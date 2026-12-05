//! ZSP frame encoding errors.

use thiserror::Error;

/// Errors raised while encoding ZSP frames.
#[derive(Debug, Error)]
pub enum ZspEncodeError {
    /// Invalid data for encoding.
    #[error("Invalid data for encoding: {0}")]
    InvalidData(String),

    /// Invalid encoder state.
    #[error("Invalid encoder state: {0}")]
    InvalidState(String),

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

    /// Depth limit exceeded.
    #[error("Depth limit exceeded: {current} > {max}")]
    DepthLimit {
        /// Current depth.
        current: usize,
        /// Maximum allowed depth.
        max: usize,
    },

    /// Compression error.
    #[error("Compression error: {0}")]
    CompressionError(String),

    /// Serialization error.
    #[error("Serialization error for {type_name}: {reason}")]
    SerializationError {
        /// Name of the type being serialized.
        type_name: String,
        /// Failure reason.
        reason: String,
    },

    /// A string contains invalid characters.
    #[error("String contains invalid characters (CR/LF): {0}")]
    InvalidStringFormat(String),

    /// I/O error during encoding.
    #[error("I/O error during encoding: {0}")]
    IoError(#[from] std::io::Error),
}
