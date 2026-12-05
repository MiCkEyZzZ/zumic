//! Sorted set commands for managing members ordered by numeric scores.
//!
//! This module defines commands for adding and removing members, retrieving
//! members by rank or score, inspecting member scores and ranks, and performing
//! operations across multiple sorted sets.
//!
//! The available commands follow the Redis sorted set command conventions:
//!
//! - [`ZAddCommand`] adds a member with an associated score.
//! - [`ZRemCommand`] removes a member.
//! - [`ZRangeCommand`] retrieves members in ascending score order by rank.
//! - [`ZRevRangeCommand`] retrieves members in descending score order by rank.
//! - [`ZScoreCommand`] retrieves a member's score.
//! - [`ZCardCommand`] returns the number of members.
//! - [`ZRankCommand`] and [`ZRevRankCommand`] retrieve a member's rank in
//!   ascending or descending score order.
//! - [`ZCountCommand`] counts members within a score range.
//! - [`ZIncrByCommand`] increments a member's score.
//! - [`ZRangeByScoreCommand`] retrieves members within a score range.
//! - [`ZRangeByLexCommand`] retrieves members within a lexicographical range.
//! - [`ZUnionStoreCommand`] computes the union of multiple sorted sets and
//!   stores the result.
//! - [`ZInterStoreCommand`] computes the intersection of multiple sorted sets
//!   and stores the result.
//! - [`ZPopMinCommand`] and [`ZPopMaxCommand`] remove and return members with
//!   the lowest or highest scores.
//!
//! These command types are defined, but their execution logic has not been
//! implemented yet. Each command implements [`CommandExecute`].

use crate::{CommandExecute, StorageEngine, StoreError, Value};

/// Adds a member with an associated score to a sorted set.
#[derive(Debug)]
pub struct ZAddCommand {
    /// Key identifying the target sorted set
    pub key: String,

    /// Member to add to the sorted set
    pub member: String,

    /// Score associated with the member
    pub score: f64,
}

impl CommandExecute for ZAddCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZADD is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZADD"
    }
}

/// Removes a member from a sorted set.
#[derive(Debug)]
pub struct ZRemCommand {
    /// Key identifying the target sorted set
    pub key: String,

    /// Member to remove
    pub member: String,
}

impl CommandExecute for ZRemCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZREM is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZREM"
    }
}

/// Retrieves members from a sorted set in ascending score order.
#[derive(Debug)]
pub struct ZRangeCommand {
    /// Key identifying the target sorted set
    pub key: String,

    /// Starting rank of the requested range
    pub start: i64,

    /// Ending rank of the requested range
    pub stop: i64,
}

impl CommandExecute for ZRangeCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZRANGE is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZRANGE"
    }
}

/// Retrieves the score associated with a sorted set member.
#[derive(Debug)]
pub struct ZScoreCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Member whose score will be retrieved.
    pub member: String,
}

impl CommandExecute for ZScoreCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZSCORE is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZSCORE"
    }
}

/// Returns the number of members in a sorted set.
#[derive(Debug)]
pub struct ZCardCommand {
    /// Key identifying the target sorted set.
    pub key: String,
}

impl CommandExecute for ZCardCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZCARD is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZCARD"
    }
}

/// Retrieves members from a sorted set in descending score order.
#[derive(Debug)]
pub struct ZRevRangeCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Starting rank of the requested range.
    pub start: i64,

    /// Ending rank of the requested range.
    pub stop: i64,
}

impl CommandExecute for ZRevRangeCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZREVRANGE is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZREVRANGE"
    }
}

/// Retrieves the zero-based rank of a member in ascending score order.
#[derive(Debug)]
pub struct ZRankCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Member whose rank will be retrieved.
    pub member: String,
}

impl CommandExecute for ZRankCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZRANK is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZRANK"
    }
}

/// Retrieves the zero-based rank of a member in descending score order.
#[derive(Debug)]
pub struct ZRevRankCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Member whose reverse rank will be retrieved.
    pub member: String,
}

impl CommandExecute for ZRevRankCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZREVRANK is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZREVRANK"
    }
}

/// Counts sorted set members whose scores fall within a specified range.
#[derive(Debug)]
pub struct ZCountCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Lower bound of the score range.
    pub min: f64,

    /// Upper bound of the score range.
    pub max: f64,
}

impl CommandExecute for ZCountCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZCOUNT is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZCOUNT"
    }
}

/// Increments the score of a sorted set member.
#[derive(Debug)]
pub struct ZIncrByCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Member whose score will be incremented.
    pub member: String,

    /// Amount by which to adjust the member's score.
    pub increment: f64,
}

impl CommandExecute for ZIncrByCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZINCRBY is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZINCRBY"
    }
}

/// Retrieves sorted set members whose scores fall within a specified range.
#[derive(Debug)]
pub struct ZRangeByScoreCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Lower bound of the score range.
    pub min: f64,

    /// Upper bound of the score range.
    pub max: f64,
}

impl CommandExecute for ZRangeByScoreCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZRANGEBYSCORE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZRANGEBYSCORE"
    }
}

/// Retrieves sorted set members within a lexicographical range.
#[derive(Debug)]
pub struct ZRangeByLexCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Lower bound of the lexicographical range.
    pub min: String,

    /// Upper bound of the lexicographical range.
    pub max: String,
}

impl CommandExecute for ZRangeByLexCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZRANGEBYLEX is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZRANGEBYLEX"
    }
}

/// Computes the union of multiple sorted sets and stores the result.
#[derive(Debug)]
pub struct ZUnionStoreCommand {
    /// Key under which the resulting sorted set will be stored.
    pub destination: String,

    /// Keys identifying the sorted sets to combine.
    pub keys: Vec<String>,
}

impl CommandExecute for ZUnionStoreCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZUNIONSTORE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZUNIONSTORE"
    }
}

/// Computes the intersection of multiple sorted sets and stores the result.
#[derive(Debug)]
pub struct ZInterStoreCommand {
    /// Key under which the resulting sorted set will be stored.
    pub destination: String,

    /// Keys identifying the sorted sets to intersect.
    pub keys: Vec<String>,
}

impl CommandExecute for ZInterStoreCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZINTERSTORE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZINTERSTORE"
    }
}

/// Removes and retrieves members with the lowest scores from a sorted set.
#[derive(Debug)]
pub struct ZPopMinCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Optional maximum number of members to remove and return.
    pub count: Option<usize>,
}

impl CommandExecute for ZPopMinCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZPOPMIN is not implemented yet");
    }

    fn command_name(&self) -> &'static str {
        "ZPOPMIN"
    }
}

/// Removes and retrieves members with the highest scores from a sorted set.
#[derive(Debug)]
pub struct ZPopMaxCommand {
    /// Key identifying the target sorted set.
    pub key: String,

    /// Optional maximum number of members to remove and return.
    pub count: Option<usize>,
}

impl CommandExecute for ZPopMaxCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("ZPOPMAX is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "ZPOPMAX"
    }
}
