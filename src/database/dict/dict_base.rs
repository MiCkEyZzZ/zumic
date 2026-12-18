//! Core dictionary (hash table) implementation.
//!
//! Provides [`Dict`], a hash table with incremental rehashing, automatic
//! growth/shrink, pluggable hashing, and an
//! [`Entry`](crate::database::entry::Entry) API for in-place mutation.
//!
//! The dictionary keeps two tables: `ht[0]` is the primary table and `ht[1]` is
//! used as the destination while a rehash is in progress. Rehashing moves a
//! bounded number of entries per operation so that no single call performs the
//! full migration.

use std::{
    fmt::{self, Debug},
    hash::{BuildHasher, Hash},
    marker::PhantomData,
};

use ahash::RandomState;
use serde::{
    de::{SeqAccess, Visitor},
    ser::SerializeSeq,
    Deserialize, Deserializer, Serialize, Serializer,
};

use crate::database::entry::{Entry, OccupiedEntry, VacantEntry};

/// Initial table size (a power of two).
const INITIAL_SIZE: usize = 4;

/// Minimum number of entries to move during a single rehash step.
const REHASH_MIN_ENTRIES: usize = 8;

/// Maximum number of empty buckets to skip during a single rehash step.
const REHASH_MAX_EMPTY_VISITS: usize = 64;

/// Load factor below which automatic shrinking is triggered.
const SHRINK_RATIO: f64 = 0.25;

/// A single entry in a collision chain.
#[derive(PartialEq, Eq, Clone)]
pub struct DictNode<K, V> {
    /// The entry's key.
    pub(crate) key: K,

    /// The entry's value.
    pub(crate) val: V,

    /// The next entry in the same bucket chain.
    pub(crate) next: Option<Box<DictNode<K, V>>>,
}

/// A single hash table: a bucket vector, its size mask, and the number of used
/// entries.
#[derive(Debug, PartialEq, Eq, Clone)]
struct HashTable<K, V> {
    /// Buckets, each holding the head of a collision chain.
    buckets: Vec<Option<Box<DictNode<K, V>>>>,

    /// Mask used to map a hash to a bucket index (`capacity - 1`).
    size_mask: usize,

    /// Number of entries stored in this table.
    used: usize,
}

/// A hash table with incremental rehashing and a pluggable hasher.
pub struct Dict<K, V, S = RandomState> {
    /// The primary table and the temporary rehash destination.
    ht: [HashTable<K, V>; 2],

    /// Index of the next `ht[0]` bucket to migrate, or `-1` when not rehashing.
    rehash_idx: isize,

    /// Builder used to hash keys.
    hasher_builder: S,
}

/// An iterator over a [`Dict`] yielding shared key-value references.
pub struct DictIter<'a, K, V> {
    /// The two tables being traversed.
    tables: [&'a HashTable<K, V>; 2],

    /// Index of the table currently being traversed (`0` or `1`).
    table_idx: usize,

    /// Index of the next bucket to inspect.
    bucket_idx: usize,

    /// The next node in the current collision chain, if any.
    current_entry: Option<&'a DictNode<K, V>>,
}

impl<K, V> DictNode<K, V> {
    #[allow(clippy::unnecessary_box_returns)]
    /// Allocates a new chain node with the given key, value, and successor.
    #[inline]
    fn new(
        key: K,
        val: V,
        next: Option<Box<DictNode<K, V>>>,
    ) -> Box<Self> {
        Box::new(DictNode { key, val, next })
    }
}

impl<K, V> HashTable<K, V> {
    /// Creates a table with capacity for `cap` buckets.
    ///
    /// The capacity is rounded up to a power of two (at least
    /// [`INITIAL_SIZE`]). A `cap` of zero produces an uninitialized table.
    fn with_capacity(cap: usize) -> Self {
        if cap == 0 {
            return HashTable {
                buckets: Vec::new(),
                size_mask: 0,
                used: 0,
            };
        }

        let sz = cap.next_power_of_two().max(INITIAL_SIZE);
        let mut buckets = Vec::with_capacity(sz);
        buckets.resize_with(sz, || None);

        HashTable {
            buckets,
            size_mask: sz - 1,
            used: 0,
        }
    }

    /// Resets the table to an empty, uninitialized state.
    fn clear(&mut self) {
        self.buckets.clear();
        self.size_mask = 0;
        self.used = 0;
    }

    /// Returns `true` if the table is uninitialized (has no buckets).
    #[inline]
    const fn is_empty_table(&self) -> bool {
        self.buckets.is_empty()
    }

    /// Returns the capacity (number of buckets).
    #[inline]
    const fn capacity(&self) -> usize {
        self.buckets.len()
    }
}

impl<K, V> Dict<K, V, RandomState>
where
    K: Hash + Eq,
{
    /// Creates a new empty dictionary using [`ahash::RandomState`].
    #[must_use]
    pub fn new() -> Self {
        Dict::with_hasher(RandomState::new())
    }

    /// Creates a dictionary with preallocated capacity using
    /// [`ahash::RandomState`].
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Dict::with_capacity_and_hasher(cap, RandomState::new())
    }
}

impl<K, V, S> Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    /// Creates an empty dictionary with the given hash builder.
    pub fn with_hasher(hasher_builder: S) -> Self {
        Dict {
            ht: [HashTable::with_capacity(0), HashTable::with_capacity(0)],
            rehash_idx: -1,
            hasher_builder,
        }
    }

    /// Creates a dictionary with preallocated capacity and the given hash
    /// builder.
    pub fn with_capacity_and_hasher(
        cap: usize,
        hasher_builder: S,
    ) -> Self {
        let init = HashTable::with_capacity(if cap == 0 { 0 } else { cap });

        Dict {
            ht: [init, HashTable::with_capacity(0)],
            rehash_idx: -1,
            hasher_builder,
        }
    }
}

impl<K, V, S> Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    /// Inserts a `(key, val)` pair.
    ///
    /// If the key already exists, its value is replaced. The call may first
    /// grow the table and migrate a bounded number of entries if a rehash is in
    /// progress.
    ///
    /// # Returns
    /// `true` if a new entry was inserted, `false` if an existing value was
    /// replaced.
    pub fn insert(
        &mut self,
        key: K,
        val: V,
    ) -> bool {
        self.expand_if_needed();
        self.rehash_step();

        let hash = self.make_hash(&key);

        for table_idx in 0..=1 {
            if self.ht[table_idx].is_empty_table() {
                if !self.is_rehashing() {
                    break;
                }

                continue;
            }

            let slot = (hash as usize) & self.ht[table_idx].size_mask;
            let mut cur = &mut self.ht[table_idx].buckets[slot];

            while let Some(ref mut e) = cur {
                if e.key == key {
                    e.val = val;
                    return false;
                }

                cur = &mut e.next;
            }

            if !self.is_rehashing() {
                break;
            }
        }

        let table_idx = usize::from(self.is_rehashing());
        let slot = (hash as usize) & self.ht[table_idx].size_mask;
        let next = self.ht[table_idx].buckets[slot].take();

        self.ht[table_idx].buckets[slot] = Some(DictNode::new(key, val, next));
        self.ht[table_idx].used += 1;

        true
    }

    /// Returns `Some(&V)` for `key`, or `None` if it is absent.
    pub fn get(
        &self,
        key: &K,
    ) -> Option<&V> {
        let hash = self.make_hash(key);

        for table_idx in 0..=1 {
            if self.ht[table_idx].is_empty_table() {
                if !self.is_rehashing() {
                    break;
                }

                continue;
            }

            let slot = (hash as usize) & self.ht[table_idx].size_mask;
            let mut cur = &self.ht[table_idx].buckets[slot];

            while let Some(ref e) = cur {
                if &e.key == key {
                    return Some(&e.val);
                }

                cur = &e.next;
            }

            if !self.is_rehashing() {
                break;
            }
        }

        None
    }

    /// Returns `Some(&mut V)` for `key`, or `None` if it is absent.
    ///
    /// May perform one rehash step before searching when a rehash is in
    /// progress.
    pub fn get_mut(
        &mut self,
        key: &K,
    ) -> Option<&mut V> {
        if self.is_rehashing() {
            self.rehash_step();
        }

        let hash = self.make_hash(key);
        let rehashing = self.is_rehashing();
        let (left, right) = self.ht.split_at_mut(1);
        let t0: &mut HashTable<K, V> = &mut left[0];
        let t1: &mut HashTable<K, V> = &mut right[0];

        if !t0.is_empty_table() {
            let slot = (hash as usize) & t0.size_mask;

            if let Some(v) = Self::find_val_mut(&mut t0.buckets[slot], key) {
                return Some(v);
            }
        }

        if rehashing && !t1.is_empty_table() {
            let slot = (hash as usize) & t1.size_mask;

            if let Some(v) = Self::find_val_mut(&mut t1.buckets[slot], key) {
                return Some(v);
            }
        }

        None
    }

    /// Removes `key` from the dictionary.
    ///
    /// # Returns
    /// `true` if an entry was removed, `false` if the key was absent.
    pub fn remove(
        &mut self,
        key: &K,
    ) -> bool {
        if self.is_rehashing() {
            self.rehash_step();
        }

        let hash = self.make_hash(key);

        for table_idx in 0..=1 {
            let table = &mut self.ht[table_idx];

            if table.is_empty_table() {
                if !self.is_rehashing() {
                    break;
                }

                continue;
            }

            let slot = (hash as usize) & table.size_mask;

            if Self::remove_from_chain_iter(&mut table.buckets[slot], key) {
                table.used -= 1;

                // Проверяем shrink только после реального удаления из ht[0],
                // ВАЖНО! не из ht[1], который временный при рехешировании.
                if table_idx == 0 {
                    self.shrink_if_needed();
                }

                return true;
            }

            if !self.is_rehashing() {
                break;
            }
        }

        false
    }

    /// Returns an [`Entry`] for in-place access to `key`.
    ///
    /// The entry is either [`Entry::Occupied`] when the key exists or
    /// [`Entry::Vacant`] otherwise. May grow the table and perform one rehash
    /// step before returning.
    pub fn entry(
        &mut self,
        key: K,
    ) -> Entry<'_, K, V, S> {
        self.expand_if_needed();
        self.rehash_step();

        let hash = self.make_hash(&key);
        let rehashing = self.is_rehashing();

        let ht_ptr = self.ht.as_mut_ptr();

        unsafe {
            // ht[0]
            let t0 = &mut *ht_ptr.add(0);

            if !t0.is_empty_table() {
                let slot_idx = (hash as usize) & t0.size_mask;

                if let Some(slot) = Self::find_entry_slot(&mut t0.buckets[slot_idx], &key) {
                    return Entry::Occupied(OccupiedEntry {
                        slot,
                        used: &mut t0.used,
                    });
                }
            }

            // ht[1]
            if rehashing {
                let t1 = &mut *ht_ptr.add(1);

                if !t1.is_empty_table() {
                    let slot_idx = (hash as usize) & t1.size_mask;

                    if let Some(slot) = Self::find_entry_slot(&mut t1.buckets[slot_idx], &key) {
                        return Entry::Occupied(OccupiedEntry {
                            slot,
                            used: &mut t1.used,
                        });
                    }
                }
            }

            // insert target
            let target = if rehashing {
                &mut *ht_ptr.add(1)
            } else {
                &mut *ht_ptr.add(0)
            };

            let slot_idx = (hash as usize) & target.size_mask;

            Entry::Vacant(VacantEntry {
                key,
                slot: &mut target.buckets[slot_idx],
                used: &mut target.used,
                _marker: PhantomData,
            })
        }
    }

    /// Returns the total number of entries across both tables.
    #[inline]
    pub const fn len(&self) -> usize {
        self.ht[0].used + self.ht[1].used
    }

    /// Returns `true` if the dictionary contains no entries.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the current capacity (number of buckets) of the primary table.
    #[inline]
    pub const fn capacity(&self) -> usize {
        self.ht[0].capacity()
    }

    /// Removes all entries and cancels any in-progress rehash.
    pub fn clear(&mut self) {
        self.ht[0].clear();
        self.ht[1].clear();
        self.rehash_idx = -1;
    }

    /// Reserves space for at least `additional` more entries.
    ///
    /// If the primary table is already large enough, this is a no-op;
    /// otherwise a full rehash into an appropriately sized table is forced.
    pub fn reserve(
        &mut self,
        additional: usize,
    ) {
        let needed = self.len() + additional;
        let current_cap = self.ht[0].capacity();

        // Если уже достаточно места с учётом load factor <= 1 - ничего не
        // делаем
        if current_cap >= needed {
            return;
        }

        // Форсируем полное рехеширование в таблицу нужного размера.
        self.force_rehash_to(needed);
    }

    /// Shrinks the allocated memory to the minimum required for the current
    /// number of entries.
    pub fn shrink_to_fit(&mut self) {
        let used = self.len();

        let target = if used == 0 {
            0
        } else {
            used.next_power_of_two().max(INITIAL_SIZE)
        };

        // Уже оптимально
        if self.ht[0].capacity() <= target && !self.is_rehashing() {
            return;
        }

        self.force_rehash_to(target);
    }

    /// Returns an iterator over the `(&K, &V)` pairs.
    pub const fn iter(&self) -> DictIter<'_, K, V> {
        DictIter {
            tables: [&self.ht[0], &self.ht[1]],
            table_idx: 0,
            bucket_idx: 0,
            current_entry: None,
        }
    }

    /// Computes the hash of `key` using `self.hasher_builder`.
    #[inline]
    fn make_hash(
        &self,
        key: &K,
    ) -> u64 {
        self.hasher_builder.hash_one(key)
    }

    /// Searches a collision chain and returns a mutable reference to the value
    /// for `key`.
    fn find_val_mut<'a>(
        mut head: &'a mut Option<Box<DictNode<K, V>>>,
        key: &K,
    ) -> Option<&'a mut V> {
        while let Some(ref mut boxed) = head {
            if &boxed.key == key {
                return Some(&mut boxed.val);
            }

            head = &mut boxed.next;
        }

        None
    }

    /// Returns a mutable reference to the chain slot holding `key`, if present.
    fn find_entry_slot<'a>(
        head: &'a mut Option<Box<DictNode<K, V>>>,
        key: &K,
    ) -> Option<&'a mut Option<Box<DictNode<K, V>>>> {
        let mut cur = head;

        loop {
            let found = cur.as_ref().is_some_and(|n| &n.key == key);

            if found {
                return Some(cur);
            }

            if cur.is_none() {
                return None;
            }

            cur = &mut cur.as_mut().unwrap().next;
        }
    }

    /// Iteratively removes the first node with `key` from the chain `head`,
    /// without recursion.
    fn remove_from_chain_iter(
        head: &mut Option<Box<DictNode<K, V>>>,
        key: &K,
    ) -> bool {
        let mut cur = head;

        loop {
            match cur {
                None => return false,
                Some(node) if &node.key == key => {
                    // Изымаем текущий узел, подставляя вместо него его хвост.
                    *cur = node.next.take();

                    return true;
                }
                Some(node) => {
                    cur = &mut node.next;
                }
            }
        }
    }

    /// Returns `true` if a rehash is currently in progress.
    #[inline]
    const fn is_rehashing(&self) -> bool {
        self.rehash_idx != -1
    }

    /// Performs one adaptive step of incremental rehashing.
    ///
    /// Moves at least [`REHASH_MIN_ENTRIES`] entries, stopping early after
    /// [`REHASH_MAX_EMPTY_VISITS`] consecutive empty buckets once at least one
    /// entry has been moved. Finalizes the rehash when `ht[0]` is exhausted.
    fn rehash_step(&mut self) {
        if !self.is_rehashing() {
            return;
        }

        let mut entries_moved = 0;
        let mut empty_visits = 0;

        while entries_moved < REHASH_MIN_ENTRIES || empty_visits < REHASH_MAX_EMPTY_VISITS {
            let idx = usize::try_from(self.rehash_idx).expect("rehash_idx must be non-negative");

            if idx >= self.ht[0].capacity() {
                self.ht[0] = std::mem::replace(&mut self.ht[1], HashTable::with_capacity(0));
                self.rehash_idx = -1;
                return;
            }

            if self.ht[0].buckets[idx].is_none() {
                empty_visits += 1;
                self.rehash_idx += 1;

                if empty_visits >= REHASH_MAX_EMPTY_VISITS && entries_moved > 0 {
                    return;
                }

                continue;
            }

            let mut entry_opt = self.ht[0].buckets[idx].take();

            while let Some(mut e) = entry_opt {
                entry_opt = e.next.take();

                let slot = (self.make_hash(&e.key) as usize) & self.ht[1].size_mask;

                e.next = self.ht[1].buckets[slot].take();

                self.ht[1].buckets[slot] = Some(e);
                self.ht[0].used -= 1;
                self.ht[1].used += 1;

                entries_moved += 1;
            }

            self.rehash_idx += 1;

            empty_visits = 0;
        }
    }

    /// Starts rehashing into a larger table when the load factor is `>= 1`.
    ///
    /// The first insertion initializes `ht[0]` instead of starting a rehash.
    fn expand_if_needed(&mut self) {
        if self.is_rehashing() {
            return;
        }

        let size = self.ht[0].capacity();
        let used = self.ht[0].used;

        if size == 0 {
            // Первая вставка: инициализируем ht[0] вместо запуска
            // рехеширования.
            self.ht[0] = HashTable::with_capacity(INITIAL_SIZE);
        } else if used >= size {
            // Load factor ≥ 1: начинаем рехеширование в таблицу вдвое большего
            // размера.
            self.ht[1] = HashTable::with_capacity(size * 2);
            self.rehash_idx = 0;
        }
    }

    /// Starts shrinking when the load factor drops below [`SHRINK_RATIO`].
    fn shrink_if_needed(&mut self) {
        if self.is_rehashing() {
            return;
        }

        let size = self.ht[0].capacity();
        let used = self.ht[0].used;

        // Защита от слишком маленьких таблиц
        if size <= INITIAL_SIZE {
            return;
        }

        let shrink_value = (size as f64 * SHRINK_RATIO).max(0.0);

        #[allow(
            clippy::cast_sign_loss,
            reason = "The value is clamped to be non-negative."
        )]
        let shrink_threshold = shrink_value as usize;

        if used < shrink_threshold {
            let new_size = (size / 2).max(INITIAL_SIZE);

            self.ht[1] = HashTable::with_capacity(new_size);
            self.rehash_idx = 0;
        }
    }

    /// Forces a full (non-incremental) rehash into a table with capacity
    /// `target_cap`.
    ///
    /// Any in-progress rehash is finished first. A `target_cap` of zero drops
    /// all entries, which is used by `shrink_to_fit` on an empty dictionary.
    fn force_rehash_to(
        &mut self,
        target_cap: usize,
    ) {
        // Сначала завершим текущее рехеширование если оно идёт.
        if self.is_rehashing() {
            self.finish_rehash();
        }

        let new_cap = if target_cap == 0 {
            0
        } else {
            target_cap.next_power_of_two().max(INITIAL_SIZE)
        };

        // Если цель совпадает с текущей — ничего не делаем.
        if self.ht[0].capacity() == new_cap {
            return;
        }

        let mut new_table = HashTable::with_capacity(new_cap);
        let hasher = &self.hasher_builder;

        // Переносим все элементы напрямую — без инкрементности.
        for bucket in &mut self.ht[0].buckets {
            let mut entry_opt = bucket.take();

            while let Some(mut e) = entry_opt {
                entry_opt = e.next.take();

                if new_cap == 0 {
                    // target_cap == 0: просто дропаем элементы (shrink_to_fit
                    // на пустом).
                    continue;
                }

                let hash = hasher.hash_one(&e.key);
                let slot = (hash as usize) & new_table.size_mask;
                e.next = new_table.buckets[slot].take();
                new_table.buckets[slot] = Some(e);
                new_table.used += 1;
            }
        }

        self.ht[0] = new_table;
        self.ht[1].clear();
        self.rehash_idx = -1;
    }

    /// Forces the current rehash to complete, moving all remaining entries
    /// from `ht[0]` to `ht[1]` and finalizing the swap.
    fn finish_rehash(&mut self) {
        if !self.is_rehashing() {
            return;
        }

        let len = self.ht[0].capacity();
        let rehash_idx = usize::try_from(self.rehash_idx)
            .expect("rehash_idx must be non-negative while rehashing");

        for idx in rehash_idx..len {
            let mut entry_opt = self.ht[0].buckets[idx].take();

            while let Some(mut e) = entry_opt {
                entry_opt = e.next.take();

                let slot = (self.make_hash(&e.key) as usize) & self.ht[1].size_mask;

                e.next = self.ht[1].buckets[slot].take();

                self.ht[1].buckets[slot] = Some(e);
                self.ht[0].used -= 1;
                self.ht[1].used += 1;
            }
        }

        self.ht[0] = std::mem::replace(&mut self.ht[1], HashTable::with_capacity(0));
        self.rehash_idx = -1;
    }
}

impl<K: Debug, V: Debug> Debug for DictNode<K, V> {
    /// Formats the node's key and value.
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_struct("DictNode")
            .field("key", &self.key)
            .field("val", &self.val)
            .finish_non_exhaustive()
    }
}

impl<K, V> Default for Dict<K, V, RandomState>
where
    K: Hash + Eq,
{
    /// Creates an empty dictionary with the default hasher.
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V, S> Debug for Dict<K, V, S>
where
    K: Hash + Eq + Debug,
    V: Debug,
    S: BuildHasher,
{
    /// Formats the dictionary as a map of entries.
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<K, V, S> Clone for Dict<K, V, S>
where
    K: Hash + Eq + Clone,
    V: Clone,
    S: BuildHasher + Clone,
{
    /// Creates an independent copy of the dictionary, preserving table state
    /// and the hasher.
    fn clone(&self) -> Self {
        Dict {
            ht: [self.ht[0].clone(), self.ht[1].clone()],
            rehash_idx: self.rehash_idx,
            hasher_builder: self.hasher_builder.clone(),
        }
    }
}

impl<K, V, S> PartialEq for Dict<K, V, S>
where
    K: Hash + Eq,
    V: PartialEq,
    S: BuildHasher,
{
    /// Compares two dictionaries by their key-value contents.
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        if self.len() != other.len() {
            return false;
        }

        self.iter().all(|(k, v)| other.get(k) == Some(v))
    }
}

impl<K, V, S> Eq for Dict<K, V, S>
where
    K: Hash + Eq,
    V: Eq,
    S: BuildHasher,
{
}

impl<K, V, S> Serialize for Dict<K, V, S>
where
    K: Hash + Eq + Serialize,
    V: Serialize,
    S: BuildHasher,
{
    /// Serializes the dictionary as a sequence of `(key, value)` pairs.
    fn serialize<Ser>(
        &self,
        serializer: Ser,
    ) -> Result<Ser::Ok, Ser::Error>
    where
        Ser: Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(self.len()))?;

        for (k, v) in self {
            seq.serialize_element(&(k, v))?;
        }

        seq.end()
    }
}

impl<'de, K, V, S> Deserialize<'de> for Dict<K, V, S>
where
    K: Hash + Eq + Deserialize<'de>,
    V: Deserialize<'de>,
    S: BuildHasher + Default,
{
    /// Deserializes a sequence of `(key, value)` pairs into a dictionary.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        /// Visitor that builds a [`Dict`] from a sequence of pairs.
        struct DictVisitor<K, V, S>(PhantomData<(K, V, S)>);

        impl<'de, K, V, S> Visitor<'de> for DictVisitor<K, V, S>
        where
            K: Hash + Eq + Deserialize<'de>,
            V: Deserialize<'de>,
            S: BuildHasher + Default,
        {
            /// The dictionary produced by the visitor.
            type Value = Dict<K, V, S>;

            /// Describes the expected input format.
            fn expecting(
                &self,
                f: &mut fmt::Formatter,
            ) -> fmt::Result {
                write!(f, "sequence of (key, value) pairs")
            }

            /// Builds a dictionary from a sequence of key-value pairs.
            fn visit_seq<A>(
                self,
                mut seq: A,
            ) -> Result<Self::Value, A::Error>
            where
                A: SeqAccess<'de>,
            {
                let mut dict = Dict::with_hasher(S::default());

                while let Some((k, v)) = seq.next_element::<(K, V)>()? {
                    dict.insert(k, v);
                }

                Ok(dict)
            }
        }

        deserializer.deserialize_seq(DictVisitor(PhantomData))
    }
}

impl<'a, K, V> Iterator for DictIter<'a, K, V> {
    /// A reference to a key-value pair in the dictionary.
    type Item = (&'a K, &'a V);

    /// Advances the iterator and returns the next pair.
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            // Отдаём текущий элемент цепочки, если он есть.
            if let Some(entry) = self.current_entry.take() {
                self.current_entry = entry.next.as_deref();

                return Some((&entry.key, &entry.val));
            }

            // Бакеты текущей таблицы исчерпаны.
            if self.bucket_idx >= self.tables[self.table_idx].buckets.len() {
                // Переходим к ht[1], если она непуста (идёт рехеширование).
                if self.table_idx == 0 && !self.tables[1].is_empty_table() {
                    self.table_idx = 1;
                    self.bucket_idx = 0;

                    continue;
                }

                return None;
            }

            // Берём следующий бакет.
            self.current_entry = self.tables[self.table_idx].buckets[self.bucket_idx].as_deref();
            self.bucket_idx += 1;
        }
    }
}

impl<'a, K, V, S> IntoIterator for &'a Dict<K, V, S>
where
    K: Hash + Eq,
    S: BuildHasher,
{
    /// The key-value reference pair yielded by the iterator.
    type Item = (&'a K, &'a V);

    /// The iterator type used for borrowed dictionaries.
    type IntoIter = DictIter<'a, K, V>;

    /// Creates an iterator over the dictionary.
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use rustc_hash::FxBuildHasher;

    use super::*;

    #[test]
    fn test_basic_insert_get() {
        let mut d = Dict::new();

        assert!(d.insert("a", 1));
        assert!(d.insert("b", 2));
        assert_eq!(d.get(&"a"), Some(&1));
        assert_eq!(d.get(&"b"), Some(&2));
        assert_eq!(d.get(&"c"), None);
        assert!(!d.insert("a", 10));
        assert_eq!(d.get(&"a"), Some(&10));
    }

    #[test]
    fn test_insert_updates_existing_key() {
        let mut d = Dict::new();

        assert!(d.insert("key", 42));
        assert!(!d.insert("key", 100));
        assert_eq!(d.get(&"key"), Some(&100));
    }

    #[test]
    fn test_removal() {
        let mut d = Dict::new();

        d.insert("x", 100);

        assert_eq!(d.get(&"x"), Some(&100));
        assert!(d.remove(&"x"));
        assert_eq!(d.get(&"x"), None);
        assert!(!d.remove(&"x"));
    }

    #[test]
    fn test_rehash_behavior() {
        let mut d = Dict::new();

        for i in 0..100 {
            d.insert(i, i * 10);
        }

        for i in 0..100 {
            assert_eq!(d.get(&i), Some(&(i * 10)));
        }

        assert_eq!(d.len(), 100);
    }

    #[test]
    fn test_rehash_with_removal() {
        let mut d = Dict::new();

        for i in 0..20 {
            d.insert(i, i);
        }

        for i in 0..10 {
            assert!(d.remove(&i));
        }

        for i in 0..10 {
            assert_eq!(d.get(&i), None);
        }

        for i in 10..20 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_clear_dict() {
        let mut d = Dict::new();

        d.insert("k", "v");
        d.clear();

        assert_eq!(d.len(), 0);
        assert_eq!(d.get(&"k"), None);
    }

    #[test]
    fn test_clear_and_reuse() {
        let mut d = Dict::new();

        d.insert("a", 1);
        d.clear();

        assert_eq!(d.len(), 0);
        assert!(d.insert("a", 2));
        assert_eq!(d.get(&"a"), Some(&2));
    }

    #[test]
    fn test_iteration_work() {
        let mut d = Dict::new();

        d.insert("x", 1);
        d.insert("y", 2);
        d.insert("z", 3);

        let mut seen = vec![];

        for (k, v) in &d {
            seen.push((k, *v));
        }

        seen.sort();

        assert_eq!(seen, vec![(&"x", 1), (&"y", 2), (&"z", 3)]);
    }

    #[test]
    fn test_empty_iterator() {
        let d: Dict<&str, i32> = Dict::new();
        let mut iter = d.iter();

        assert_eq!(iter.next(), None);
    }

    #[test]
    fn test_get_does_not_require_mut() {
        let mut d = Dict::new();

        d.insert("a", 1u32);
        d.insert("b", 2u32);

        // Оба get работают на иммутабельной ссылке
        let d_ref: &Dict<_, _> = &d;
        let va = d_ref.get(&"a");
        let vb = d_ref.get(&"b");

        assert_eq!(va, Some(&1));
        assert_eq!(vb, Some(&2));
    }

    #[test]
    fn test_get_mut_modifies_in_place() {
        let mut d = Dict::new();

        d.insert("counter", 0u64);
        *d.get_mut(&"counter").unwrap() += 10;
        *d.get_mut(&"counter").unwrap() += 5;

        assert_eq!(d.get(&"counter"), Some(&15));
    }

    #[test]
    fn test_mut_missing_key() {
        let mut d: Dict<&str, i32> = Dict::new();

        assert!(d.get_mut(&"ghost").is_none());
    }

    #[test]
    fn test_first_insert_into_empty_table() {
        let mut d = Dict::new();

        // Внутренние таблицы изначально пусты.
        assert!(d.ht[0].is_empty_table());
        assert!(d.ht[1].is_empty_table());
        assert!(!d.is_rehashing());

        d.insert("key", 42);

        // После первой вставки ht[0] должен быть инициализирован
        assert!(!d.ht[0].is_empty_table());
        assert_eq!(d.ht[0].used, 1);
        assert_eq!(d.get(&"key"), Some(&42));
        assert!(!d.is_rehashing());
    }

    #[test]
    fn test_insert_then_remove_single() {
        let mut d = Dict::new();

        assert!(d.insert("only", 99));
        assert_eq!(d.len(), 1);
        assert!(d.remove(&"only"));
        assert_eq!(d.len(), 0);
        assert_eq!(d.get(&"only"), None);
    }

    #[test]
    fn test_remove_from_empty_dict() {
        let mut d: Dict<&str, i32> = Dict::new();

        assert!(!d.remove(&"missing"));
    }

    #[test]
    fn test_long_chain_no_stack_overflow() {
        let mut d = Dict::new();

        for i in 0..10_000u64 {
            d.insert(i, i);
        }

        // удаляем все элементы - итеративный `remove_from_chain_iter`
        // не должен паниковать из-за стека.
        for i in 0..10_000u64 {
            assert!(d.remove(&i));
        }

        assert_eq!(d.len(), 0);
    }

    #[test]
    fn test_with_capacity_preallocates() {
        let mut d: Dict<u32, u32> = Dict::with_capacity(128);

        assert!(!d.is_rehashing());

        for i in 0..64u32 {
            d.insert(i, i);
        }

        for i in 0..64u32 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_with_hasher_fxhash() {
        let mut d: Dict<u64, u64, FxBuildHasher> = Dict::with_hasher(FxBuildHasher);

        for i in 0..100u64 {
            d.insert(i, i * 3);
        }

        for i in 0..100u64 {
            assert_eq!(d.get(&i), Some(&(i * 3)));
        }

        assert_eq!(d.len(), 100);
    }

    #[test]
    fn test_new_uses_ahash_by_default() {
        let mut d: Dict<u32, u32> = Dict::new();

        for i in 0..50 {
            d.insert(i, i * 2);
        }

        for i in 0..50 {
            assert_eq!(d.get(&i), Some(&(i * 2)));
        }
    }

    #[test]
    fn test_with_capacity_and_hasher_fxhash() {
        let mut d: Dict<&str, i32, FxBuildHasher> =
            Dict::with_capacity_and_hasher(64, FxBuildHasher);

        d.insert("one", 1);
        d.insert("two", 2);

        assert_eq!(d.get(&"one"), Some(&1));
        assert_eq!(d.get(&"two"), Some(&2));
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn test_two_instances_independent() {
        let mut d1: Dict<u32, u32> = Dict::new();
        let mut d2: Dict<u32, u32> = Dict::new();

        for i in 0..20 {
            d1.insert(i, i);
            d2.insert(i, i * 2);
        }

        for i in 0..20 {
            assert_eq!(d1.get(&i), Some(&i));
            assert_eq!(d2.get(&i), Some(&(i * 2)));
        }
    }

    #[test]
    fn test_repeated_insert_remove_cycles() {
        let mut d = Dict::new();

        for cycle in 0..10u32 {
            for i in 0..50u32 {
                d.insert(i, cycle * 50 + i);
            }

            for i in 0..50u32 {
                assert_eq!(d.get(&i), Some(&(cycle * 50 + i)));
            }

            for i in 0..50u32 {
                assert!(d.remove(&i));
            }

            assert_eq!(d.len(), 0);
        }
    }

    #[test]
    fn test_no_degradation_ahash() {
        const N: u64 = 10_000;
        let mut d: Dict<u64, u64> = Dict::new();

        for i in 0..N {
            d.insert(i, i);
        }

        assert_eq!(d.len() as u64, N);

        for i in 0..N {
            assert_eq!(d.get(&i), Some(&i), "ключ {i} не найден");
        }
    }

    #[test]
    fn test_no_degradation_fxhash() {
        const N: u64 = 10_000;
        let mut d: Dict<u64, u64, FxBuildHasher> = Dict::with_hasher(FxBuildHasher);

        for i in 0..N {
            d.insert(i, i);
        }

        for i in 0..N {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_get_on_new_dict() {
        let d: Dict<u32, u32> = Dict::new();

        assert_eq!(d.get(&0), None);
        assert_eq!(d.get(&42), None);
    }

    #[test]
    fn test_len_during_rehash() {
        let mut d = Dict::new();

        // Вставляем достаточно элементов для начала рехеширования.
        for i in 0..8u32 {
            d.insert(i, i);
        }

        // Вне зависимости от стадии рехеширования len должен быть точным.
        assert_eq!(d.len(), 8);
    }

    #[test]
    fn test_get_mut_visible_via_get() {
        let mut d = Dict::new();

        d.insert("score", 100i32);

        if let Some(v) = d.get_mut(&"score") {
            *v += 50;
        }

        assert_eq!(d.get(&"score"), Some(&150));
    }

    #[test]
    fn test_iter_single_element() {
        let mut d = Dict::new();

        d.insert("solo", 7u8);

        let pairs: Vec<_> = d.iter().collect();

        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0], (&"solo", &7u8));
    }

    #[test]
    fn test_serde_roundtrip_ahash() {
        let mut original: Dict<String, i32> = Dict::new();

        for i in 0..50i32 {
            original.insert(format!("key_{i}"), i * 10);
        }

        let json = serde_json::to_string(&original).expect("serialize failed");
        let restored: Dict<String, i32> = serde_json::from_str(&json).expect("deserialize failed");

        assert_eq!(original.len(), restored.len());

        for i in 0..50i32 {
            let k = format!("key_{i}");

            assert_eq!(original.get(&k), restored.get(&k));
        }
    }

    #[test]
    fn test_serde_empty_dict() {
        let empty: Dict<u32, u32> = Dict::new();
        let json = serde_json::to_string(&empty).unwrap();

        assert_eq!(json, "[]");

        let restored: Dict<u32, u32> = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.len(), 0);
    }

    #[test]
    fn test_serde_deserialized_dict_is_functional() {
        let mut d: Dict<u32, u32> = Dict::new();

        d.insert(1, 10);
        d.insert(2, 20);

        let json = serde_json::to_string(&d).unwrap();
        let mut restored: Dict<u32, u32> = serde_json::from_str(&json).unwrap();

        restored.insert(3, 30);

        assert_eq!(restored.get(&1), Some(&10));
        assert_eq!(restored.get(&2), Some(&20));
        assert_eq!(restored.get(&3), Some(&30));
    }

    #[test]
    fn test_serde_roundtrip_fxhash() {
        let mut original: Dict<String, u64, FxBuildHasher> = Dict::with_hasher(FxBuildHasher);

        original.insert("alpha".into(), 1);
        original.insert("beta".into(), 2);
        original.insert("gamma".into(), 3);

        let json = serde_json::to_string(&original).unwrap();
        let restored: Dict<String, u64, FxBuildHasher> = serde_json::from_str(&json).unwrap();

        assert_eq!(restored.len(), 3);
        assert_eq!(restored.get(&"alpha".into()), Some(&1));
        assert_eq!(restored.get(&"beta".into()), Some(&2));
        assert_eq!(restored.get(&"gamma".into()), Some(&3));
    }

    #[test]
    fn test_partial_eq_same_content() {
        let mut d1: Dict<u32, u32> = Dict::new();
        let mut d2: Dict<u32, u32> = Dict::new();

        for i in 0..10 {
            d1.insert(i, i);
            d2.insert(i, i);
        }

        assert_eq!(d1, d2);
    }

    #[test]
    fn test_partial_eq_different_content() {
        let mut d1: Dict<u32, u32> = Dict::new();
        let mut d2: Dict<u32, u32> = Dict::new();

        d1.insert(1, 10);
        d2.insert(1, 99);

        assert_ne!(d1, d2);
    }

    #[test]
    fn test_clone_produces_independent_copy() {
        let mut original: Dict<u32, u32> = Dict::new();

        for i in 0..20 {
            original.insert(i, i);
        }

        let mut cloned = original.clone();

        cloned.insert(0, 999);

        assert_eq!(original.get(&0), Some(&0));
        assert_eq!(cloned.get(&0), Some(&999));
    }

    #[test]
    fn test_debug_format() {
        let mut d: Dict<&str, i32> = Dict::new();

        d.insert("x", 42);

        let s = format!("{d:?}");

        assert!(s.contains('x') && s.contains("42"));
    }

    #[test]
    fn test_iter_during_rehash() {
        let mut d = Dict::new();

        for i in 0..100 {
            d.insert(i, i);
        }

        let mut seen = std::collections::HashSet::new();

        for (k, v) in &d {
            assert_eq!(*k, *v);

            seen.insert(*k);
        }

        assert_eq!(seen.len(), 100);
    }

    #[test]
    fn test_shrink_reduces_capacity_and_preserves_data() {
        let mut d = Dict::with_capacity(1024);

        for i in 0..512 {
            d.insert(i, i);
        }

        let cap_before = d.capacity();

        for i in 0..400 {
            assert!(d.remove(&i));
        }

        // должен запуститься shrink
        d.rehash_step();
        d.rehash_step();
        d.rehash_step();

        let cap_after = d.capacity();

        assert!(cap_after < cap_before, "capacity did not shrink");

        for i in 400..512 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_reserve_increases_capacity() {
        let mut d = Dict::new();

        d.reserve(1000);

        assert!(d.capacity() >= 1000);

        for i in 0..1000 {
            d.insert(i, i);
        }

        for i in 0..1000 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_shrink_to_fit_exact() {
        let mut d = Dict::with_capacity(1024);

        for i in 0..10 {
            d.insert(i, i);
        }

        d.shrink_to_fit();

        assert!(d.capacity() <= 16);

        for i in 0..10 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_force_rehash_preserves_all_keys() {
        let mut d = Dict::new();

        for i in 0..500 {
            d.insert(i, i * 10);
        }

        d.force_rehash_to(2048);

        for i in 0..500 {
            assert_eq!(d.get(&i), Some(&(i * 10)));
        }

        assert_eq!(d.len(), 500);
    }

    #[test]
    fn test_insert_while_rehashing() {
        let mut d = Dict::new();

        for i in 0..100 {
            d.insert(i, i);
        }

        // вставка во время продолжающегося rehash
        for i in 100..200 {
            d.insert(i, i);
        }

        for i in 0..200 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_remove_while_rehashing() {
        let mut d = Dict::new();

        for i in 0..200 {
            d.insert(i, i);
        }

        for i in 0..100 {
            assert!(d.remove(&i));
        }

        for i in 0..100 {
            assert_eq!(d.get(&i), None);
        }

        for i in 100..200 {
            assert_eq!(d.get(&i), Some(&i));
        }
    }

    #[test]
    fn test_massive_random_operations() {
        let mut d = Dict::new();
        let mut reference = std::collections::HashMap::new();

        for i in 0..10_000 {
            d.insert(i, i);
            reference.insert(i, i);
        }

        for i in 0..5000 {
            d.remove(&i);
            reference.remove(&i);
        }

        for (k, v) in reference {
            assert_eq!(d.get(&k), Some(&v));
        }

        assert_eq!(d.len(), 5000);
    }

    #[test]
    fn test_capacity_is_power_of_two() {
        let mut d = Dict::new();

        for i in 0..500 {
            d.insert(i, i);
        }

        let cap = d.capacity();

        assert!(cap.is_power_of_two());
    }

    #[test]
    fn test_shrink_to_fit_empty() {
        let mut d = Dict::new();

        for i in 0..100 {
            d.insert(i, i);
        }

        for i in 0..100 {
            d.remove(&i);
        }

        d.shrink_to_fit();

        assert_eq!(d.len(), 0);
    }

    #[test]
    fn test_iter_after_shrink() {
        let mut d = Dict::new();

        for i in 0..100 {
            d.insert(i, i);
        }

        for i in 0..50 {
            d.remove(&i);
        }

        let mut count = 0;

        for (k, v) in &d {
            assert_eq!(k, v);
            count += 1;
        }

        assert_eq!(count, 50);
    }
}
