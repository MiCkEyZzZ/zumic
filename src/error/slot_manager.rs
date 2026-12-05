//! Slot manager migration and rebalance errors.

use std::sync::PoisonError;

use thiserror::Error;

/// [`SlotManager`] runtime errors during migration and rebalance.
#[derive(Debug, Error)]
pub enum SlotManagerError {
    /// A migration is already active for the slot.
    #[error("migration already active for slot {0}")]
    MigrationActive(u16),

    /// No active migration exists for the slot.
    #[error("no active migration for slot {0}")]
    NoActiveMigration(u16),

    /// The slot is already queued for migration.
    #[error("slot {0} already queued for migration")]
    SlotAlreadyQueued(u16),

    /// Invalid shard ID.
    #[error("invalid shard id: {0}")]
    InvalidShard(usize),

    /// I/O failure during migration.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),

    /// Invalid slot number.
    #[error("invalid slot {0}")]
    InvalidSlot(u16),

    /// A lock was poisoned.
    #[error("lock poisoned")]
    PoisonedLock,

    /// Generic error with a text message.
    #[error("{0}")]
    Other(String),
}

/// Result alias for the [`SlotManager`] API.
pub type Result<T> = std::result::Result<T, SlotManagerError>;

/// Converts a poisoned lock error.
impl<T> From<PoisonError<T>> for SlotManagerError {
    fn from(_: PoisonError<T>) -> Self {
        SlotManagerError::PoisonedLock
    }
}

impl From<String> for SlotManagerError {
    fn from(s: String) -> Self {
        SlotManagerError::Other(s)
    }
}

impl From<&str> for SlotManagerError {
    fn from(s: &str) -> Self {
        SlotManagerError::Other(s.to_string())
    }
}
