//! Command implementations and exports for Zumic.
//!
//! This module organizes commands by functional area and provides a shared
//! interface for executing them against a storage engine. Commands are parsed
//! outside this module, converted into command-specific types, and executed
//! through the [`CommandExecute`] trait.
//!
//! # Role in architecture
//!
//! This module is the **canonical command/semantics layer** for the server.
//! Protocol adapters (ZSP/text/CLI) should map input into these command types
//! (or `StoreCommand`) and return mapped results/errors, without duplicating
//! business logic.
//!
//! Functional groups:
//!
//! - [`auth`] — authentication and access control.
//! - [`bitmap`] — bitmap operations such as setting, retrieving, and counting
//!   bits.
//! - [`execute`] — the shared [`CommandExecute`] trait and command execution
//!   support.
//! - [`float`] — floating-point arithmetic and value operations.
//! - [`geo`] — geospatial commands and location queries.
//! - [`hash`] — hash field storage, retrieval, and numeric operations.
//! - [`hll`] — [`HyperLogLog`] commands for approximate cardinality estimation.
//! - [`int`] — integer arithmetic and counter operations.
//! - [`keys`] — key management and utility commands.
//! - [`list`] — list insertion, removal, retrieval, and inspection.
//! - [`pubsub`] — channel messaging and subscription management.
//! - [`server`] — server connectivity, introspection, and lifecycle commands.
//! - [`set`] — set membership and set operations.
//! - [`stream`] — stream entry and consumer group commands.
//! - [`string`] — string storage, retrieval, and manipulation.
//! - [`timeseries`] — time-series creation, sample insertion, and queries.
//! - [`zset`] — sorted set operations based on member scores.
//!
//! Command types are re-exported from their respective modules to provide
//! a convenient public API. Some command execution paths are not implemented
//! yet.

pub mod auth;
pub mod bitmap;
pub mod execute;
pub mod float;
pub mod geo;
pub mod hash;
pub mod hll;
pub mod int;
pub mod keys;
pub mod list;
pub mod pubsub;
pub mod server;
pub mod set;
pub mod stream;
pub mod string;
pub mod timeseries;
pub mod zset;

pub use auth::*;
pub use bitmap::*;
pub use execute::*;
pub use float::*;
pub use geo::*;
pub use hash::*;
pub use hll::*;
pub use int::*;
pub use keys::*;
pub use list::*;
pub use server::*;
pub use set::*;
pub use stream::*;
pub use string::*;
pub use timeseries::*;
pub use zset::*;
