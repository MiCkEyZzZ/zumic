//! Incremental rehashing.

use std::time::{Duration, Instant};

use crate::{
    database::{dict_table::DictTable, dict_trait::DictType},
    Dict,
};

/// Empty buckets a step may skip per bucket it was asked to migrate (the same
/// ratio as Redis `dictRehash`).
pub const EMPTY_VISITS_PER_BUCKET: usize = 10;

/// Buckets migrated per batch of [`Dict::rehash_for`] between clock reads.
const TIMED_BATCH: usize = 100;

impl<K, V, T: DictType<K>> Dict<K, V, T> {
    /// Migrates at most `n` non-empty buckets and skips at most `10 * n` empty
    /// ones. The cost of one call is bounded by `n`, not by the table size.
    ///
    /// Returns `true` while the rehash is still in progress.
    ///
    /// # Panics
    ///
    /// Panics if `rehashidx` is negative while rehashing, or if the next
    /// bucket index does not fit in `isize` — both indicate a corrupted
    /// rehashing state.
    pub fn rehash(
        &mut self,
        n: usize,
    ) -> bool {
        if !self.is_rehashing() {
            return false;
        }

        let mut buckets_left = n;
        let mut empty_visits = n.saturating_mul(EMPTY_VISITS_PER_BUCKET);

        let Self {
            tables,
            rehashidx,
            strategy,
            ..
        } = self;
        let [from, to] = tables;

        'migrate: while buckets_left > 0 && from.len > 0 {
            let mut idx = usize::try_from(*rehashidx).expect("rehashidx is non-negative");

            while from.table.get(idx).is_some_and(Option::is_none) {
                idx += 1;
                empty_visits -= 1;

                if empty_visits == 0 {
                    *rehashidx = isize::try_from(idx).expect("bucket index fits isize");

                    return true;
                }
            }

            if idx >= from.capacity {
                debug_assert!(
                    false,
                    "rehashidx ran past the old table while entries remain"
                );

                break 'migrate;
            }

            let mut chain = from.table[idx].take();

            while let Some(mut node) = chain {
                chain = node.next.take();

                let bucket = to.bucket_of(strategy.hash(&node.key));

                node.next = to.table[bucket].take();
                to.table[bucket] = Some(node);
                from.len -= 1;
                to.len += 1;
            }

            *rehashidx = isize::try_from(idx + 1).expect("bucket index fits isize");
            buckets_left -= 1;
        }

        if from.len == 0 {
            *from = std::mem::replace(to, DictTable::empty());
            *rehashidx = -1;

            return false;
        }

        true
    }

    /// One step: [`rehash(1)`](Self::rehash).
    pub fn rehash_step(&mut self) -> bool {
        self.rehash(1)
    }

    /// Runs up to `steps` single-bucket steps.
    pub fn rehash_steps(
        &mut self,
        steps: usize,
    ) {
        for _ in 0..steps {
            if !self.rehash_step() {
                break;
            }
        }
    }

    /// One step for maintenance tasks; returns `true` while rehashing.
    pub fn maintenance_step(&mut self) -> bool {
        self.rehash_step()
    }

    /// Rehashes in batches until the rehash completes or `budget` elapses.
    /// Returns `true` if no rehash remains.
    pub fn rehash_for(
        &mut self,
        budget: Duration,
    ) -> bool {
        let start = Instant::now();

        while self.is_rehashing() {
            if start.elapsed() >= budget {
                return false;
            }

            self.rehash(TIMED_BATCH);
        }

        true
    }

    /// Completes the current rehash at once. O(remaining entries).
    pub fn finish_rehash(&mut self) {
        while self.rehash(TIMED_BATCH) {}
    }

    /// Step run by every mutating operation.
    #[inline]
    pub(crate) fn rehash_on_operation(&mut self) {
        if self.rehashidx != -1 {
            self.rehash(self.config.rehash_buckets_per_op);
        }
    }
}
