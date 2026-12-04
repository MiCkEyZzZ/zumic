//! Sparse [`HyperLogLog`] register storage.
//!
//! Stores only non-zero registers in a [`BTreeMap`] and tracks the threshold
//! at which the HLL should convert to the dense representation.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Threshold for automatic sparse-to-dense switching.
pub const DEFAULT_SPARSE_THRESHOLD: usize = 3000;

/// Sparse [`HyperLogLog`] representation with configurable precision.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HllSparse<const P: usize> {
    /// Map of non-zero registers: index -> value.
    registers: BTreeMap<usize, u8>,

    /// Threshold for switching to the dense encoding.
    threshold: usize,
}

impl<const P: usize> HllSparse<P> {
    /// Creates a new sparse HLL with the default threshold.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_threshold(DEFAULT_SPARSE_THRESHOLD)
    }

    /// Creates a new sparse HLL with the given threshold.
    #[must_use]
    pub const fn with_threshold(threshold: usize) -> Self {
        Self {
            registers: BTreeMap::new(),
            threshold,
        }
    }

    /// Sets a register value.
    #[inline]
    pub fn set_register(
        &mut self,
        index: usize,
        value: u8,
    ) -> bool {
        if value == 0 {
            return false;
        }

        match self.registers.get(&index) {
            Some(&current) if current >= value => false,
            _ => {
                self.registers.insert(index, value);
                true
            }
        }
    }

    /// Returns the register value (0 if it was never set).
    #[must_use]
    #[inline]
    pub fn get_register(
        &self,
        index: usize,
    ) -> u8 {
        self.registers.get(&index).copied().unwrap_or(0)
    }

    /// Checks whether conversion to the dense representation is needed.
    #[must_use]
    pub fn should_convert_to_dense(&self) -> bool {
        self.registers.len() > self.threshold
    }

    /// Checks whether the sparse HLL is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.registers.is_empty()
    }

    /// Returns the number of stored non-zero registers.
    #[must_use]
    pub fn len(&self) -> usize {
        self.registers.len()
    }

    /// Iterates over the non-zero registers in ascending index order.
    pub fn iter(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        self.registers.iter().map(|(&k, &v)| (k, v))
    }

    /// Returns the approximate heap memory used by the [`BTreeMap`], in bytes.
    /// Does not include `size_of::<HllSparse>()`, to avoid double counting in
    /// aggregate totals.
    #[must_use]
    pub fn memory_footprint(&self) -> usize {
        // Heuristic: ~32 bytes per BTreeMap node (may be adjusted).
        const BTREE_NODE_OVERHEAD: usize = 32;

        self.registers.len().saturating_mul(BTREE_NODE_OVERHEAD)
    }

    /// Merges another sparse HLL into this one.
    pub fn merge(
        &mut self,
        other: &HllSparse<P>,
    ) {
        for (&index, &value) in &other.registers {
            self.set_register(index, value);
        }
    }

    /// Removes all stored registers.
    pub fn clear(&mut self) {
        self.registers.clear();
    }

    /// Counts the zero registers out of `total_register` total registers.
    #[must_use]
    pub fn count_zeros(
        &self,
        total_register: usize,
    ) -> usize {
        total_register - self.registers.len()
    }
}

impl<const P: usize> Default for HllSparse<P> {
    /// Creates a new empty sparse HLL by default.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_new_sparse() {
        let sparse = HllSparse::<14>::new();

        assert!(sparse.is_empty());
        assert_eq!(sparse.len(), 0);
        assert_eq!(sparse.threshold, DEFAULT_SPARSE_THRESHOLD);
    }

    #[test]
    fn test_set_and_get_register() {
        let mut sparse = HllSparse::<14>::new();

        assert!(sparse.set_register(100, 5));
        assert_eq!(sparse.get_register(100), 5);
        assert_eq!(sparse.len(), 1);
        assert!(!sparse.set_register(100, 3));
        assert_eq!(sparse.get_register(100), 5);
        assert_eq!(sparse.len(), 1);
        assert!(sparse.set_register(100, 7));
        assert_eq!(sparse.get_register(100), 7);
        assert_eq!(sparse.len(), 1);
        assert_eq!(sparse.get_register(200), 0);
    }

    #[test]
    fn test_zero_value_not_stored() {
        let mut sparse = HllSparse::<14>::new();

        assert!(!sparse.set_register(100, 0));
        assert!(sparse.is_empty());
    }

    #[test]
    fn test_should_convert_to_dense() {
        let mut sparse = HllSparse::<14>::with_threshold(10);

        // Добавляем меньше threshold
        for i in 0..10 {
            sparse.set_register(i, 1);
        }

        assert!(!sparse.should_convert_to_dense());

        // Добавляем больше threshold
        sparse.set_register(10, 1);

        assert!(sparse.should_convert_to_dense());
    }

    #[test]
    fn test_merge() {
        let mut sparse1 = HllSparse::<14>::new();

        sparse1.set_register(100, 5);
        sparse1.set_register(200, 3);

        let mut sparse2 = HllSparse::<14>::new();

        sparse2.set_register(100, 3); // меньше, чем в sparse1
        sparse2.set_register(200, 7); // больше, чем в sparse1
        sparse2.set_register(300, 4); // новый регистр
        sparse1.merge(&sparse2);

        assert_eq!(sparse1.get_register(100), 5); // max(5, 3)
        assert_eq!(sparse1.get_register(200), 7); // max(3, 7)
        assert_eq!(sparse1.get_register(300), 4); // новый
        assert_eq!(sparse1.len(), 3);
    }

    #[test]
    fn test_count_zeros() {
        let mut sparse = HllSparse::<14>::new();

        sparse.set_register(0, 1);
        sparse.set_register(1, 2);
        sparse.set_register(2, 3);

        assert_eq!(sparse.count_zeros(10), 7); // 10 - 3 = 7
    }

    #[test]
    fn test_memory_footprint() {
        let mut sparse = HllSparse::<14>::new();
        let empty_size = sparse.memory_footprint();

        // Добавляем несколько регистров
        for i in 0..100 {
            sparse.set_register(i, 1);
        }

        let filled_size = sparse.memory_footprint();

        assert!(filled_size > empty_size);
    }

    #[test]
    fn test_clear() {
        let mut sparse = HllSparse::<14>::new();

        sparse.set_register(100, 5);
        sparse.set_register(200, 3);

        assert!(!sparse.is_empty());

        sparse.clear();

        assert!(sparse.is_empty());
        assert_eq!(sparse.len(), 0);
    }

    #[test]
    fn test_iter() {
        let mut sparse = HllSparse::<14>::new();

        sparse.set_register(100, 5);
        sparse.set_register(50, 3);
        sparse.set_register(200, 7);

        let collected: Vec<_> = sparse.iter().collect();

        // BTreeMap гарантирует упорядоченность
        assert_eq!(collected.len(), 3);
        assert_eq!(collected[0], (50, 3));
        assert_eq!(collected[1], (100, 5));
        assert_eq!(collected[2], (200, 7));
    }

    #[test]
    fn test_different_precisions() {
        let sparse4 = HllSparse::<4>::new();
        let sparse14 = HllSparse::<14>::new();
        let sparse18 = HllSparse::<18>::new();

        // Все должны работать одинаково
        assert!(sparse4.is_empty());
        assert!(sparse14.is_empty());
        assert!(sparse18.is_empty());
    }

    #[test]
    fn test_serialization() {
        let mut sparse = HllSparse::<14>::new();

        sparse.set_register(100, 5);
        sparse.set_register(200, 3);

        let serialized = bincode::serialize(&sparse).unwrap();
        let deserialized: HllSparse<14> = bincode::deserialize(&serialized).unwrap();

        assert_eq!(sparse, deserialized);
    }

    #[test]
    fn test_merge_idempotent() {
        let mut sparse = HllSparse::<14>::new();

        for i in 0..100 {
            sparse.set_register(i, (i % 63 + 1) as u8);
        }

        let before = sparse.clone();

        sparse.merge(&before);

        assert_eq!(sparse, before);
    }

    #[test]
    fn test_memory_monotonic_growth() {
        let mut sparse = HllSparse::<14>::new();
        let mut last = sparse.memory_footprint();

        for i in 0..200 {
            sparse.set_register(i, 1);

            let now = sparse.memory_footprint();

            assert!(now >= last);

            last = now;
        }
    }
}
