//! Time-series commands for creating, inserting, querying, and deleting
//! samples.
//!
//! This module defines commands for managing time-series data, including
//! series configuration, timestamped numeric samples, range queries,
//! and sample deletion.
//!
//! The available commands follow the [`RedisTimeSeries`] command conventions:
//!
//! - [`TsCreateCommand`] creates a time series with optional retention settings
//!   and labels.
//! - [`TsAddCommand`] adds a timestamped numeric sample to a time series.
//! - [`TsGetCommand`] retrieves the latest sample.
//! - [`TsRangeCommand`] retrieves samples within an inclusive timestamp range,
//!   optionally limiting the number of results.
//! - [`TsDelCommand`] deletes samples within an inclusive timestamp range.
//!
//! Timestamps and retention periods are expressed in milliseconds.
//! These command types are defined, but their execution logic has not been
//! implemented yet. Each command implements [`CommandExecute`].

use crate::CommandExecute;

/// Creates a time series with the specified configuration.
#[derive(Debug)]
pub struct TsCreateCommand {
    /// Key under which the time series will be stored
    pub key: String,

    /// Optional data retention period in milliseconds
    ///
    /// When specified, samples older than the retention period may be removed
    pub retention_ms: Option<u64>,

    /// Labels associated with the time series as key-value pairs
    pub labels: Vec<(String, String)>,
}

impl CommandExecute for TsCreateCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("TS.CREATE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "TS.CREATE"
    }
}

/// Adds a sample to an existing time series.
#[derive(Debug)]
pub struct TsAddCommand {
    /// Key identifying the target time series
    pub key: String,

    /// Sample timestamp, expressed in milliseconds
    pub timestamp: u64,

    /// Numeric value of the sample
    pub value: f64,
}

impl CommandExecute for TsAddCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("TS.ADD is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "TS.ADD"
    }
}

/// Retrieves the latest sample from a time series.
#[derive(Debug)]
pub struct TsGetCommand {
    /// Key identifying the target time series
    pub key: String,
}

impl CommandExecute for TsGetCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("TS.GET is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "TS.GET"
    }
}

/// Retrieves samples within a specified timestamp range.
#[derive(Debug)]
pub struct TsRangeCommand {
    /// Key identifying the target time series
    pub key: String,

    /// Inclusive start timestamp of the requested range, in milliseconds
    pub from: u64,

    /// Inclusive end timestamp of the requested range, in milliseconds
    pub to: u64,

    /// Optional maximum number of samples to return
    pub count: Option<usize>,
}

impl CommandExecute for TsRangeCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("TS.RANGE is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "TS.RANGE"
    }
}

/// Deletes samples within a specified timestamp range.
#[derive(Debug)]
pub struct TsDelCommand {
    /// Key identifying the target time series
    pub key: String,

    /// Inclusive start timestamp of the deletion range, in milliseconds
    pub from: u64,

    /// Inclusive end timestamp of the deletion range, in milliseconds
    pub to: u64,
}

impl CommandExecute for TsDelCommand {
    fn execute(
        &self,
        _store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        unimplemented!("TS.DEL is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "TS.DEL"
    }
}
