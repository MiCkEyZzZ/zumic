//! The dictionary itself: lookups, insertion, and removal.

use std::{borrow::Borrow, fmt, hash::Hash};

use crate::database::{
    dict_config::DictConfig,
    dict_entry::{Entry, OccupiedEntry, VacantEntry},
    dict_error::ResizeError,
    dict_hashing::StandardDictType,
    dict_table::{DictNode, DictTable},
    dict_trait::DictType,
};

/// A hash table with incremental rehashing.
pub struct Dict<K, V, T> {
    pub(crate) tables: [DictTable<K, V>; 2],
    /// Index of the next bucket of `tables[0]` to migrate, or `-1`.
    pub(crate) rehashidx: isize,
    pub(crate) strategy: T,
    pub(crate) config: DictConfig,
}

impl<K, V, T> Dict<K, V, T> {
    /// Creates a dictionary with the default configuration.
    pub fn with_type(strategy: T) -> Self {
        Self::with_type_and_config(strategy, DictConfig::default())
    }

    /// Creates a dictionary with an explicit configuration.
    pub fn with_type_and_config(
        strategy: T,
        config: DictConfig,
    ) -> Self {
        let config = config.normalized();

        Self {
            tables: [DictTable::new(config.min_capacity), DictTable::empty()],
            rehashidx: -1,
            strategy,
            config,
        }
    }

    /// The active configuration.
    pub const fn config(&self) -> &DictConfig {
        &self.config
    }

    /// Number of entries.
    pub const fn len(&self) -> usize {
        self.tables[0].len + self.tables[1].len
    }

    /// `true` if there are no entries.
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Number of buckets the dictionary is growing or shrinking towards.
    pub const fn capacity(&self) -> usize {
        if self.rehashidx == -1 {
            self.tables[0].capacity
        } else {
            self.tables[1].capacity
        }
    }

    /// `true` while an incremental rehash is in progress.
    #[inline]
    pub const fn is_rehashing(&self) -> bool {
        self.rehashidx != -1
    }

    /// Removes all entries and returns to the minimum table size.
    pub fn clear(&mut self) {
        self.tables = [DictTable::new(self.config.min_capacity), DictTable::empty()];
        self.rehashidx = -1;
    }
}

impl<K: Hash + Eq, V> Dict<K, V, StandardDictType> {
    /// Creates an empty dictionary with SipHash-1-3 and a random key.
    #[must_use]
    pub fn new() -> Self {
        Self::with_type(StandardDictType::default())
    }

    /// Creates a dictionary that holds `capacity` entries without growing.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let mut dict = Self::new();

        // A fresh dictionary has nothing to rehash, so this switches at once.
        let _ = dict.reserve(capacity);

        dict
    }
}

impl<K, V, T: DictType<K>> Dict<K, V, T> {
    /// Finds the node of `key`.
    #[inline]
    fn find_node<Q>(
        &self,
        hash: u64,
        key: &Q,
    ) -> Option<&DictNode<K, V>>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let old = &self.tables[0];

        // Buckets below `rehashidx` have been migrated and are empty.
        let migrated = self.rehashidx != -1 && old.bucket_of(hash) < self.rehashidx.cast_unsigned();

        if !migrated {
            if let Some(node) = old.find(hash, key, &self.strategy) {
                return Some(node);
            }
        }

        if self.rehashidx != -1 {
            return self.tables[1].find(hash, key, &self.strategy);
        }

        None
    }

    /// Mutable variant of [`find_node`](Self::find_node).
    #[inline]
    fn find_node_mut<Q>(
        &mut self,
        hash: u64,
        key: &Q,
    ) -> Option<&mut DictNode<K, V>>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let rehashing = self.rehashidx != -1;
        let migrated_below = if rehashing {
            self.rehashidx.cast_unsigned()
        } else {
            0
        };
        let Self {
            tables, strategy, ..
        } = self;
        let [old, new] = tables;

        if !(rehashing && old.bucket_of(hash) < migrated_below) {
            if let Some(node) = old.find_mut(hash, key, strategy) {
                return Some(node);
            }
        }

        if rehashing {
            return new.find_mut(hash, key, strategy);
        }

        None
    }

    /// Where `key` lives: `(table, bucket, position in chain)`.
    fn locate(
        &self,
        hash: u64,
        key: &K,
    ) -> Option<(usize, usize, usize)> {
        let rehashing = self.rehashidx != -1;
        let old = &self.tables[0];
        let bucket = old.bucket_of(hash);
        let migrated = rehashing && bucket < self.rehashidx.cast_unsigned();

        if !migrated {
            if let Some(pos) = old.position(bucket, key, &self.strategy) {
                return Some((0, bucket, pos));
            }
        }

        if rehashing {
            let new = &self.tables[1];
            let bucket = new.bucket_of(hash);

            if let Some(pos) = new.position(bucket, key, &self.strategy) {
                return Some((1, bucket, pos));
            }
        }

        None
    }

    /// Table that receives new nodes.
    #[inline]
    const fn insert_table(&self) -> usize {
        if self.rehashidx == -1 {
            0
        } else {
            1
        }
    }

    /// Adds `key` if it is absent. Returns `Ok(false)` and keeps the old value
    /// when it exists (Redis `dictAdd`).
    ///
    /// # Errors
    ///
    /// Fails only if growing the table fails.
    pub fn insert(
        &mut self,
        key: K,
        value: V,
    ) -> Result<bool, ResizeError> {
        let hash = self.strategy.hash(&key);

        self.rehash_on_operation();

        if self.locate(hash, &key).is_some() {
            return Ok(false);
        }

        self.expand_if_needed()?;

        let table = self.insert_table();

        self.tables[table].push_front(hash, key, value);

        Ok(true)
    }

    /// Inserts or overwrites; returns the previous value.
    ///
    /// # Errors
    ///
    /// Fails only if growing the table fails.
    pub fn replace(
        &mut self,
        key: K,
        value: V,
    ) -> Result<Option<V>, ResizeError> {
        match self.entry(key)? {
            Entry::Occupied(mut entry) => Ok(Some(entry.insert(value))),
            Entry::Vacant(entry) => {
                entry.insert(value);

                Ok(None)
            }
        }
    }

    /// Looks `key` up. Never moves the rehash forward.
    #[inline]
    pub fn get<Q>(
        &self,
        key: &Q,
    ) -> Option<&V>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        self.get_key_value(key).map(|(_, value)| value)
    }

    /// Looks `key` up and returns the stored key as well.
    #[inline]
    pub fn get_key_value<Q>(
        &self,
        key: &Q,
    ) -> Option<(&K, &V)>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let hash = self.strategy.hash(key);

        self.find_node(hash, key)
            .map(|node| (&node.key, &node.value))
    }

    /// `true` if `key` is present.
    #[inline]
    pub fn contains_key<Q>(
        &self,
        key: &Q,
    ) -> bool
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        self.get_key_value(key).is_some()
    }

    /// Mutable access to the value of `key`.
    pub fn get_mut<Q>(
        &mut self,
        key: &Q,
    ) -> Option<&mut V>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let hash = self.strategy.hash(key);

        self.rehash_on_operation();

        self.find_node_mut(hash, key).map(|node| &mut node.value)
    }

    /// Removes `key` and returns its value.
    pub fn remove<Q>(
        &mut self,
        key: &Q,
    ) -> Option<V>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        self.remove_entry(key).map(|(_, value)| value)
    }

    /// Removes `key` and returns the stored key and value.
    pub fn remove_entry<Q>(
        &mut self,
        key: &Q,
    ) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let hash = self.strategy.hash(key);

        self.rehash_on_operation();

        let rehashing = self.rehashidx != -1;
        let migrated_below = if rehashing {
            self.rehashidx.cast_unsigned()
        } else {
            0
        };
        let Self {
            tables, strategy, ..
        } = self;
        let [old, new] = tables;

        let mut removed = None;

        if !(rehashing && old.bucket_of(hash) < migrated_below) {
            removed = old.remove(hash, key, strategy);
        }

        if removed.is_none() && rehashing {
            removed = new.remove(hash, key, strategy);
        }

        if removed.is_some() {
            self.shrink_if_needed();
        }

        removed
    }

    /// Gets the given key's entry for in-place manipulation.
    ///
    /// # Errors
    ///
    /// Fails only if growing the table for a vacant entry fails.
    pub fn entry(
        &mut self,
        key: K,
    ) -> Result<Entry<'_, K, V, T>, ResizeError> {
        let hash = self.strategy.hash(&key);

        self.rehash_on_operation();

        if let Some((table_index, bucket, pos)) = self.locate(hash, &key) {
            return Ok(Entry::Occupied(OccupiedEntry {
                dict: self,
                key,
                table_index,
                bucket,
                pos,
            }));
        }

        self.expand_if_needed()?;

        let table_index = self.insert_table();

        Ok(Entry::Vacant(VacantEntry {
            dict: self,
            key,
            hash,
            table_index,
        }))
    }

    /// Inserts every pair, overwriting existing keys (the last one wins).
    ///
    /// # Errors
    ///
    /// Fails only if growing the table fails.
    pub fn try_extend<I>(
        &mut self,
        iter: I,
    ) -> Result<(), ResizeError>
    where
        I: IntoIterator<Item = (K, V)>,
    {
        for (key, value) in iter {
            self.replace(key, value)?;
        }

        Ok(())
    }

    /// Keeps only the entries for which `f` returns `true`.
    pub fn retain<F>(
        &mut self,
        mut f: F,
    ) where
        F: FnMut(&K, &mut V) -> bool,
    {
        for table in &mut self.tables {
            table.retain(&mut f);
        }

        self.shrink_if_needed();
    }
}

impl<K, V, T: DictType<K>> Extend<(K, V)> for Dict<K, V, T> {
    fn extend<I>(
        &mut self,
        iter: I,
    ) where
        I: IntoIterator<Item = (K, V)>,
    {
        self.try_extend(iter).expect("Dict::extend failed");
    }
}

impl<K, V, T> Default for Dict<K, V, T>
where
    T: DictType<K> + Default,
{
    fn default() -> Self {
        Self::with_type(T::default())
    }
}

impl<K: Clone, V: Clone, T: Clone> Clone for Dict<K, V, T> {
    fn clone(&self) -> Self {
        Self {
            tables: [self.tables[0].clone(), self.tables[1].clone()],
            rehashidx: self.rehashidx,
            strategy: self.strategy.clone(),
            config: self.config.clone(),
        }
    }
}

impl<K: fmt::Debug, V: fmt::Debug, T> fmt::Debug for Dict<K, V, T> {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V: PartialEq, T: DictType<K>> PartialEq for Dict<K, V, T> {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        self.len() == other.len()
            && self
                .iter()
                .all(|(key, value)| other.get(key).is_some_and(|v| v == value))
    }
}
