//! Growth and shrink policy.

use crate::{
    database::{dict_error::ResizeError, dict_table::DictTable, dict_trait::DictType},
    Dict,
};

/// Redis `HASHTABLE_MIN_FILL`: shrink when at most 1/8 full.
const MIN_FILL: usize = 8;

impl<K, V, T> Dict<K, V, T> {
    /// Starts a rehash into a table of `new_capacity` buckets.
    ///
    /// The migration then proceeds incrementally with every mutating
    /// operation. An empty dictionary switches tables at once.
    ///
    /// # Errors
    ///
    /// * [`ResizeError::InvalidCapacity`]: zero or not a power of two;
    /// * [`ResizeError::RehashInProgress`]: a rehash is already running;
    /// * [`ResizeError::AllocationFailed`]: the allocator refused.
    pub fn resize(
        &mut self,
        new_capacity: usize,
    ) -> Result<(), ResizeError>
    where
        T: DictType<K>,
    {
        if !new_capacity.is_power_of_two() {
            return Err(ResizeError::InvalidCapacity);
        }

        if self.rehashidx != -1 {
            return Err(ResizeError::RehashInProgress);
        }

        self.tables[1] = DictTable::try_new(new_capacity)?;
        self.rehashidx = 0;

        // Nothing to migrate for an empty table.
        self.rehash(0);

        Ok(())
    }

    /// Grows the table if it is full. Returns `true` if a rehash started.
    pub(crate) fn expand_if_needed(&mut self) -> Result<bool, ResizeError>
    where
        T: DictType<K>,
    {
        if self.rehashidx != -1 || !self.config.auto_expand {
            return Ok(false);
        }

        let table = &self.tables[0];

        if table.len < table.capacity {
            return Ok(false);
        }

        let target = table
            .len
            .checked_add(1)
            .and_then(usize::checked_next_power_of_two)
            .ok_or(ResizeError::CapacityOverflow)?;

        self.resize(target)?;

        Ok(true)
    }

    /// Shrinks the table if it is at most 1/8 full. Failures are ignored: a
    /// table that stays large is harmless.
    ///
    /// Removals call this themselves; call it from a periodic maintenance task
    /// as well (Redis does so in its cron), because a shrink that finishes
    /// while the dictionary is idle is not followed by a new check.
    pub fn shrink_if_needed(&mut self)
    where
        T: DictType<K>,
    {
        if self.rehashidx != -1 || !self.config.auto_shrink {
            return;
        }

        let table = &self.tables[0];

        if table.capacity <= self.config.min_capacity
            || table.len.saturating_mul(MIN_FILL) > table.capacity
        {
            return;
        }

        let target = (table.len + 1)
            .next_power_of_two()
            .max(self.config.min_capacity);

        if target < table.capacity {
            let _ = self.resize(target);
        }
    }

    /// Makes room for at least `additional` more entries without further
    /// growth. Completes a running rehash first.
    ///
    /// # Errors
    ///
    /// Same as [`resize`](Self::resize).
    pub fn reserve(
        &mut self,
        additional: usize,
    ) -> Result<(), ResizeError>
    where
        T: DictType<K>,
    {
        self.finish_rehash();

        let needed = self
            .len()
            .checked_add(additional)
            .ok_or(ResizeError::CapacityOverflow)?;

        if needed <= self.tables[0].capacity {
            return Ok(());
        }

        let target = needed
            .checked_next_power_of_two()
            .ok_or(ResizeError::CapacityOverflow)?;

        self.resize(target)
    }

    /// Shrinks the table to the smallest allowed size for the current length.
    pub fn shrink_to_fit(&mut self)
    where
        T: DictType<K>,
    {
        self.finish_rehash();

        let target = (self.len() + 1)
            .next_power_of_two()
            .max(self.config.min_capacity);

        if target < self.tables[0].capacity {
            let _ = self.resize(target);
        }
    }
}
