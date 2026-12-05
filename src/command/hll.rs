//! [`HyperLogLog`] commands for approximate cardinality estimation.
//!
//! This module defines commands for working with [`HyperLogLog`] data
//! structures, which provide memory-efficient estimates of the number of
//! distinct elements in a set.
//!
//! The available commands follow the Redis [`HyperLogLog`] command conventions:
//!
//! - [`PfAddCommand`] adds elements to a [`HyperLogLog`] structure.
//! - [`PfCountCommand`] retrieves the approximate number of distinct elements.
//! - [`PfMergeCommand`] merges multiple [`HyperLogLog`] structures into a
//!   destination structure.
//!
//! These commands are declared but their execution logic has not been
//! implemented yet. Each command implements [`CommandExecute`].

use super::CommandExecute;

/// Adds elements to a [`HyperLogLog`] data structure.
#[derive(Debug)]
pub struct PfAddCommand {
    /// Key identifying the [`HyperLogLog`] structure in the storage engine
    pub key: String,

    /// Elements to add to the [`HyperLogLog`] structure
    pub elements: Vec<String>,
}

impl CommandExecute for PfAddCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("PFADD is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PFADD"
    }
}

/// Returns the approximate cardinality of a [`HyperLogLog`] data structure.
#[derive(Debug)]
pub struct PfCountCommand {
    /// Key identifying the [`HyperLogLog`] structure in the storage engine.
    pub key: String,
}

impl CommandExecute for PfCountCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("PFCOUNT is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PFCOUNT"
    }
}

/// Merges multiple [`HyperLogLog`] data structures into a destination
/// structure.
#[derive(Debug)]
pub struct PfMergeCommand {
    /// Key identifying the destination [`HyperLogLog`] structure.
    pub data: String,

    /// Keys identifying the source [`HyperLogLog`] structures to merge.
    pub sources: Vec<String>,
}

impl CommandExecute for PfMergeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("PFMERGE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "PFMERGE"
    }
}
