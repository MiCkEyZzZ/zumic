//! ZSP serialization errors.

use thiserror::Error;

/// Errors raised during ZSP serialization.
#[derive(Debug, Error)]
pub enum ZspSerializationError {
    /// Serialization requires version negotiation.
    #[error("Serialization requires version negotiation")]
    RequiresVersionNegotiation,

    /// JSON serialization error.
    #[error("JSON serialization error: {0}")]
    JsonError(String),

    /// Data conversion error.
    #[error("Data conversion error: {0}")]
    ConversionError(String),

    /// Invalid data type for serialization.
    #[error("Invalid data type for serialization: {0}")]
    InvalidDataType(String),
}
