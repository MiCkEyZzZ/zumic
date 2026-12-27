//! Statistics and structural validation.

use crate::{
    database::{dict_error::ValidationError, dict_table::DictTable, dict_trait::DictType},
    Dict,
};

/// Chain length histogram buckets: lengths `0..=6` and `7+`.
pub const HISTOGRAM_LEN: usize = 8;

/// Shape of one table.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableStats {
    /// Number of buckets.
    pub buckets: usize,

    /// Number of entries.
    pub entries: usize,

    /// Buckets without entries.
    pub empty_buckets: usize,

    /// Longest chain.
    pub max_chain: usize,

    /// Average chain length over non-empty buckets.
    pub avg_chain: f64,

    /// `entries / buckets` (0 for an unallocated table).
    pub load_factor: f64,

    /// `histogram[n]` buckets have a chain of length `n` (last slot: `n >= 7`).
    pub histogram: [usize; HISTOGRAM_LEN],
}

/// Shape of the dictionary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DictStats {
    /// The old (or only) table and the new one during a rehash.
    pub tables: [TableStats; 2],

    /// `true` while rehashing.
    pub rehashing: bool,

    /// Next old bucket to migrate while rehashing.
    pub rehash_index: Option<usize>,
}

fn table_stats<K, V>(table: &DictTable<K, V>) -> TableStats {
    let mut stats = TableStats {
        buckets: table.capacity,
        entries: table.len,
        ..TableStats::default()
    };
    let mut non_empty = 0usize;

    for bucket in 0..table.capacity {
        let len = table.chain_len(bucket);

        stats.histogram[len.min(HISTOGRAM_LEN - 1)] += 1;

        if len == 0 {
            stats.empty_buckets += 1;
        } else {
            non_empty += 1;
            stats.max_chain = stats.max_chain.max(len);
        }
    }

    if non_empty > 0 {
        stats.avg_chain = table.len as f64 / non_empty as f64;
    }

    if table.capacity > 0 {
        stats.load_factor = table.len as f64 / table.capacity as f64;
    }

    stats
}

impl<K, V, T> Dict<K, V, T> {
    /// Collects statistics. O(number of buckets): for diagnostics, not for a
    /// hot path.
    #[must_use]
    pub fn stats(&self) -> DictStats {
        DictStats {
            tables: [table_stats(&self.tables[0]), table_stats(&self.tables[1])],
            rehashing: self.rehashidx != -1,
            rehash_index: usize::try_from(self.rehashidx).ok(),
        }
    }
}

impl<K, V, T: DictType<K>> Dict<K, V, T> {
    /// Checks every structural invariant. O(entries x chain length): for tests,
    /// fuzzing and diagnostics.
    ///
    /// # Errors
    ///
    /// Returns the first violated invariant.
    pub fn validate(&self) -> Result<(), ValidationError> {
        for (index, table) in self.tables.iter().enumerate() {
            if table.capacity != table.table.len()
                || (table.capacity != 0
                    && (!table.capacity.is_power_of_two() || table.mask != table.capacity - 1))
            {
                return Err(ValidationError::BadCapacity { table: index });
            }
        }

        let rehashing = self.rehashidx != -1;

        if rehashing {
            let valid = usize::try_from(self.rehashidx)
                .is_ok_and(|idx| idx <= self.tables[0].capacity)
                && self.tables[1].capacity > 0;

            if !valid {
                return Err(ValidationError::BadRehashIndex);
            }
        } else if self.tables[1].len != 0 || self.tables[1].capacity != 0 {
            return Err(ValidationError::SecondTableInUse);
        }

        for (index, table) in self.tables.iter().enumerate() {
            let mut counted = 0usize;

            for (bucket, slot) in table.table.iter().enumerate() {
                if index == 0
                    && rehashing
                    && bucket < self.rehashidx.cast_unsigned()
                    && slot.is_some()
                {
                    return Err(ValidationError::MigratedBucketNotEmpty { bucket });
                }

                let mut current = slot.as_deref();

                while let Some(node) = current {
                    counted += 1;

                    if table.bucket_of(self.strategy.hash(&node.key)) != bucket {
                        return Err(ValidationError::WrongBucket {
                            table: index,
                            bucket,
                        });
                    }

                    // The key must not appear again in this chain...
                    let mut other = node.next.as_deref();

                    while let Some(following) = other {
                        if self.strategy.equals(&node.key, &following.key) {
                            return Err(ValidationError::DuplicateKey);
                        }

                        other = following.next.as_deref();
                    }

                    // ...nor in the other table.
                    if rehashing && index == 0 {
                        let hash = self.strategy.hash(&node.key);

                        if self.tables[1]
                            .find(hash, &node.key, &self.strategy)
                            .is_some()
                        {
                            return Err(ValidationError::DuplicateKey);
                        }
                    }

                    current = node.next.as_deref();
                }
            }

            if counted != table.len {
                return Err(ValidationError::LenMismatch {
                    table: index,
                    stored: table.len,
                    counted,
                });
            }
        }

        Ok(())
    }
}
