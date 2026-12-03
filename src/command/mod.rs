//! Command implementations and dispatch for Zumic.
//!
//! This module groups commands by functional area and exposes them through a
//! uniform execution model. Commands are parsed outside this layer, converted
//! into executable command values, and then run against a storage engine.
//!
//! Functional groups:
//!
//! - [`auth`] — authentication and access control.
//! - [`bitmap`] — bit operations such as `SETBIT`, `GETBIT`, and `BITCOUNT`.
//! - [`execute`] — command dispatch and the shared [`CommandExecute`] trait.
//! - [`float`] — floating-point commands.
//! - [`geo`] — geospatial commands and structures.
//! - [`hash`] — hash field operations.
//! - [`hll`] — [`HyperLogLog`] commands.
//! - [`int`] — integer commands and counters.
//! - [`keys`] — generic and utility commands such as `PING`, `ECHO`, and
//!   `SELECT`.
//! - [`list`] — list commands.
//! - [`pubsub`] — publish/subscribe commands.
//! - [`server`] — server introspection and control commands.
//! - [`set`] — set commands.
//! - [`stream`] — stream commands.
//! - [`string`] — string commands.
//! - [`timeseries`] — time-series commands.
//! - [`zset`] — sorted set commands.
//!
//! Every command implements [`CommandExecute`], so callers can execute any
//! supported command through the same interface.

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
