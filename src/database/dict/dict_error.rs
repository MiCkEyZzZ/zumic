//! Error types of the dictionary.

use std::fmt;

/// Failure to start or perform a table resize.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResizeError {
    /// The requested capacity is zero or not a power of two
    InvalidCapacity,

    /// A rehash is already in progress
    RehashInProgress,

    /// The new capacity does not fit in `usize`
    CapacityOverflow,

    /// The allocator could not provide the new bucket array
    AllocationFailed,
}

/// A violated structural invariant found by
/// [`Dict::validate`](crate::dict::validate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// The stored entry count of a table differ from the nodes found
    LenMismatch {
        /// Index of the table (`0` or `1` during rehash).
        table: usize,

        /// Length stored in the table metadata.
        stored: usize,

        /// Number of nodes actually counted.
        counted: usize,
    },

    /// A key sits in a bucket that does not match its hash
    WrongBucket {
        /// Index of the table (`0` or `1` during rehash).
        table: usize,

        /// Bucket index that holds the misplaced key.
        bucket: usize,
    },

    /// A bucket that was already migrated still holds entries.
    MigratedBucketNotEmpty {
        /// Bucket index that should already be empty.
        bucket: usize,
    },

    /// `rehashidx` is out of range or inconsistent with the tables
    BadRehashIndex,

    /// The second table is populated although no rehash is running
    SecondTableInUse,

    /// The same key is stored twice (possibly in both tables)
    DuplicateKey,

    /// The table capacity is not a power of two or the mask is wrong
    BadCapacity {
        /// Index of the table (`0` or `1` during rehash).
        table: usize,
    },
}

impl fmt::Display for ResizeError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        let text = match self {
            Self::InvalidCapacity => "capacity must be a non-zero power of two",
            Self::RehashInProgress => "a rehash is already in progress",
            Self::CapacityOverflow => "requested capacity overflows usize",
            Self::AllocationFailed => "failed to allocate the bucket array",
        };

        f.write_str(text)
    }
}

impl fmt::Display for ValidationError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        write!(f, "dict invariant violated: {self:?}")
    }
}

impl std::error::Error for ResizeError {}

impl std::error::Error for ValidationError {}
