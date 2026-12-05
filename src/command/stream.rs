//! Stream commands for appending, reading, managing, and consuming stream
//! entries.
//!
//! This module defines commands for working with stream data structures,
//! including entry insertion and retrieval, range queries, trimming, deletion,
//! and consumer group operations.
//!
//! The available commands follow the Redis stream command conventions:
//!
//! - [`XAddCommand`] appends a new entry with field-value pairs.
//! - [`XReadCommand`] reads entries from one or more streams.
//! - [`XRangeCommand`] retrieves entries within an inclusive ID range.
//! - [`XRevRangeCommand`] retrieves entries within an ID range in reverse
//!   order.
//! - [`XLenCommand`] returns the number of entries in a stream.
//! - [`XDelCommand`] deletes entries by their IDs.
//! - [`XTrimCommand`] limits a stream to a maximum number of entries.
//! - [`XGroupCreateCommand`] creates a consumer group for a stream.
//! - [`XAckCommand`] acknowledges entry processing by a consumer group.
//!
//! These command types are defined, but their execution logic has not been
//! implemented yet. Each command implements [`CommandExecute`].

use super::CommandExecute;

/// Adds a new entry to a stream.
#[derive(Debug)]
pub struct XAddCommand {
    /// Key identifying the stream
    pub key: String,

    /// Field-value pairs associated with the new stream entry
    pub fileds: Vec<(String, String)>,
}

impl CommandExecute for XAddCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XADD is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XADD"
    }
}

/// Reads entries from one or more streams.
#[derive(Debug)]
pub struct XReadCommand {
    /// Stream keys and corresponding IDs from which to read entries.
    pub streams: Vec<(String, String)>,

    /// Maximum number of entries to return per stream.
    ///
    /// If `None`, no explicit entry limit is specified.
    pub count: Option<usize>,
}

impl CommandExecute for XReadCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XREAD is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XREAD"
    }
}

/// Returns stream entries within the specified ID range.
#[derive(Debug)]
pub struct XRangeCommand {
    /// Key identifying the stream.
    pub key: String,
    /// Inclusive lower bound of the entry ID range.
    pub start: String,

    /// Inclusive upper bound of the entry ID range.
    pub end: String,
}

impl CommandExecute for XRangeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XRANGE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XRANGE"
    }
}

/// Returns stream entries within the specified ID range in reverse order.
#[derive(Debug)]
pub struct XRevRangeCommand {
    /// Key identifying the stream.
    pub key: String,

    /// Starting boundary of the entry ID range.
    pub start: String,

    /// Ending boundary of the entry ID range.
    pub end: String,
}

impl CommandExecute for XRevRangeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XREVRANGE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XREVRANGE"
    }
}

/// Returns the number of entries in a stream.
#[derive(Debug)]
pub struct XLenCommand {
    /// Key identifying the stream.
    pub key: String,
}

impl CommandExecute for XLenCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XLEN is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XLEN"
    }
}

/// Deletes stream entries identified by their IDs.
#[derive(Debug)]
pub struct XDelCommand {
    /// Key identifying the stream.
    pub key: String,

    /// IDs of the entries to delete.
    pub ids: Vec<String>,
}

impl CommandExecute for XDelCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XDEL is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XDEL"
    }
}

/// Trims a stream to retain at most the specified number of entries.
#[derive(Debug)]
pub struct XTrimCommand {
    /// Key identifying the stream.
    pub key: String,

    /// Maximum number of entries to retain.
    pub max_len: usize,
}

impl CommandExecute for XTrimCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XTRIM is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XTRIM"
    }
}

/// Creates a consumer group for a stream.
#[derive(Debug)]
pub struct XGroupCreateCommand {
    /// Key identifying the stream.
    pub key: String,

    /// Name of the consumer group to create.
    pub group: String,

    /// Stream entry ID from which the group should begin reading.
    pub id: String,
}

impl CommandExecute for XGroupCreateCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XGROUP CREATE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XGROUP CREATE"
    }
}

/// Acknowledges processing of stream entries by a consumer group.
#[derive(Debug)]
pub struct XAckCommand {
    /// Key identifying the stream.
    pub key: String,

    /// Name of the consumer group acknowledging the entries.
    pub group: String,

    /// IDs of the entries to acknowledge.
    pub ids: Vec<String>,
}

impl CommandExecute for XAckCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("XACK is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "XACK"
    }
}
