//! Parsing errors for incoming data and commands.

use thiserror::Error;

/// Errors produced while parsing commands.
#[derive(Debug, Error)]
pub enum ParseError {
    /// A command must be encoded as an array.
    #[error("Expected array for command")]
    ExpectedArray,

    /// The command name must be a string.
    #[error("Command must be a string")]
    CommandMustBeString,

    /// The command contains invalid UTF-8.
    #[error("Invalid UTF-8 in command")]
    InvalidUtf8,

    /// Unknown command.
    #[error("Unknown command")]
    UnknownCommand,

    /// Invalid key for the command.
    #[error("{0}: invalid key")]
    InvalidKey(&'static str),

    /// The key is not valid UTF-8.
    #[error("{0}: key must be valid UTF-8")]
    KeyNotUtf8(&'static str),

    /// Unsupported value type for the command.
    #[error("{0}: unsupported value type")]
    InvalidValueType(&'static str),

    /// Wrong number of arguments.
    #[error("{0} requires {1} argument(s)")]
    WrongArgCount(&'static str, usize),

    /// `MSET` requires key-value pairs.
    #[error("MSET requires even number of arguments after command")]
    MSetWrongArgCount,
}
