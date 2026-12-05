//! General system and storage-engine errors.

use std::io;

use thiserror::Error;
use zumic_error::SdsError;

/// Result alias for storage-engine operations.
pub type StoreResult<T> = Result<T, StoreError>;

/// General storage-engine error type.
#[derive(Error, Debug)]
pub enum StoreError {
    // ==== System and external ====
    /// I/O error.
    #[error("IO error: {0}")]
    Io(#[from] io::Error),

    /// UTF-8 decoding failed.
    #[error("UTF-8 decoding failed: {0}")]
    Utf8(#[from] std::str::Utf8Error),

    /// SDS error.
    #[error("SDS error: {0}")]
    Sds(#[from] SdsError),

    /// JSON serialization error.
    #[error("Serialization error: {0}")]
    Serde(#[from] serde_json::Error),

    /// Lua VM error.
    #[error("Lua VM error: {0}")]
    Lua(#[from] mlua::Error),

    // ==== Command errors ====
    /// Invalid command.
    #[error("Invalid command: {0}")]
    InvalidCommand(String),

    /// Invalid data.
    #[error("Invalid data: {0}")]
    InvalidData(String),

    /// Invalid operation.
    #[error("Invalid operation: {0}")]
    InvalidOperation(String),

    /// Wrong type for the operation.
    #[error("Wrong type for operation: {0}")]
    WrongType(String),

    /// Key not found.
    #[error("Key not found")]
    KeyNotFound,

    /// Index out of bounds.
    #[error("Index out of bounds")]
    IndexOutOfBounds,

    /// Parse error.
    #[error("Parse error: {0}")]
    Parse(String),

    /// Invalid type.
    #[error("Invalid type")]
    InvalidType,

    /// Invalid value.
    #[error("Invalid value")]
    InvalidValue,

    /// Value overflow.
    #[error("Overflow value")]
    Overflow,

    /// Operation not implemented.
    #[error("Operation not implemented: {0}")]
    NotImplemented(String),

    // ==== Network and cluster ====
    /// Connection error.
    #[error("Connection error: {0}")]
    Connection(String),

    /// Cluster error.
    #[error("Cluster error: {0}")]
    Cluster(String),

    // ==== Pub/Sub ====
    /// Channel not found.
    #[error("Channel not found: {0}")]
    ChannelNotFound(String),

    /// Subscriber error.
    #[error("Subscriber error: {0}")]
    Subscriber(String),

    // ==== General ====
    /// Internal error.
    #[error("Internal error: {0}")]
    Internal(String),

    /// Lock acquisition failed.
    #[error("Lock acquisition failed: {0}")]
    LockError(String),

    /// Invalid key encoding.
    #[error("Invalid key encoding")]
    InvalidKey,

    /// File processing error.
    #[error("File processing error")]
    FileError,

    /// Operation not allowed across shards (key slot mismatch).
    #[error("Operation not allowed across shards (key slot mismatch)")]
    WrongShard,

    /// Serialization or deserialization failed.
    #[error("Serialization or deserialization failed: {0}")]
    SerdeError(String),

    /// Unknown `BITOP`.
    #[error("Unknown BITOP: {0}")]
    Syntax(String),

    /// Invalid argument.
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    /// Server shutdown.
    #[error("Server shutdown")]
    ServerShutdown,

    /// Unsupported operation.
    #[error("Unsupported operation: {0}")]
    UnsupportedOperation(String),
}
