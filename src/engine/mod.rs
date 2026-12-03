//! Storage backends and persistence machinery for Zumic.
//!
//! This module defines the shared [`Storage`] interface and the concrete
//! backends used by the server: in-memory storage, persistent storage backed by
//! AOF/ZDB, and experimental cluster/sharding support.
//!
//! It also contains the supporting pieces for durable operation: append-only
//! log integrity checks, compaction, recovery, sharding, slot management,
//! rebalancing, and engine-level metrics. Commands interact with this layer
//! through [`StorageEngine`] rather than accessing backend details directly.

pub mod aof;
pub mod aof_integrity;
pub mod cluster;
pub mod compaction;
pub mod memory;
pub mod metrics;
pub mod persistent;
pub mod rebalancer;
pub mod recovery;
pub mod sharding;
pub mod slot_manager;
pub mod storage;
pub mod store;
pub mod zdb;
pub mod zdb_protocol;

pub use aof::*;
pub use cluster::*;
pub use memory::*;
pub use persistent::*;
pub use rebalancer::*;
pub use sharding::*;
pub use slot_manager::*;
pub use storage::*;
pub use store::*;
pub use zdb::*;
pub use zdb_protocol::*;
