//! ZSP command parsing errors.

use thiserror::Error;

/// Errors raised while parsing ZSP commands.
#[derive(Debug, Error)]
pub enum ZspParserError {
    /// Unknown command.
    #[error("Unknown command")]
    UnknownCommand,

    /// Wrong number of arguments.
    #[error("Wrong number of arguments for {0}: expected {1}")]
    WrongArgCount(&'static str, usize),

    /// `MSET` arguments must be key-value pairs.
    #[error("Wrong number of arguments for MSET: arguments must be key-value pairs")]
    MSetWrongArgCount,

    /// The command must be a string.
    #[error("Command must be a string")]
    CommandMustBeString,

    /// A command must be encoded as an array.
    #[error("Expected array as command format")]
    ExpectedArray,

    /// Invalid key for the command.
    #[error("Invalid key for command {0}")]
    InvalidKey(&'static str),

    /// Invalid UTF-8 encoding.
    #[error("Invalid UTF-8 encoding")]
    InvalidUtf8,

    /// The command requires version negotiation.
    #[error("Command '{0}' requires version negotiation")]
    RequiresVersionNegotiation(String),

    /// Unexpected handshake frame.
    #[error("Unexpected handshake frame: {0}")]
    UnexpectedHandshake(String),

    /// The command is not implemented yet.
    #[error("Command '{0}' not implemented yet")]
    CommandNotImplemented(String),

    /// Extended type frames are not implemented.
    #[error("Extended type frames not implemented")]
    ExtendedTypeNotImplemented,
}
