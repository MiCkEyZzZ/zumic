//! Tunable behaviour of a dictionary.

/// Resize and rehash policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictConfig {
    /// Smallest table size; rounded up to a power of two. Default 4.
    pub min_capacity: usize,

    /// Grow the table automatically when `len >= capacity`. Default `true`.
    pub auto_expand: bool,

    /// Shrink the table automatically when it is at most 1/8 full (Redis
    /// `HASHTABLE_MIN_FILL`). Default `true`.
    pub auto_shrink: bool,

    /// Non-empty buckets migrated by every mutating operation while a rehash
    /// is in progress. Default 1.
    pub rehash_buckets_per_op: usize,
}

impl DictConfig {
    /// Fixes invalid values instead of failing at runtime.
    #[must_use]
    pub(crate) fn normalized(mut self) -> Self {
        self.min_capacity = self.min_capacity.max(1).next_power_of_two();
        self.rehash_buckets_per_op = self.rehash_buckets_per_op.max(1);

        self
    }
}

impl Default for DictConfig {
    fn default() -> Self {
        Self {
            min_capacity: 4,
            auto_expand: true,
            auto_shrink: true,
            rehash_buckets_per_op: 1,
        }
    }
}
