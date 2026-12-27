//! Entry API: a single lookup for "insert if absent / modify if present".

use crate::{database::dict_trait::DictType, Dict};

/// A view into a single entry.
pub enum Entry<'a, K, V, T> {
    /// The key is present.
    Occupied(OccupiedEntry<'a, K, V, T>),
    /// The key is absent.
    Vacant(VacantEntry<'a, K, V, T>),
}

/// An occupied entry. Remembers where the node is, so accessing it does not
/// hash or compare keys again.
pub struct OccupiedEntry<'a, K, V, T> {
    pub(crate) dict: &'a mut Dict<K, V, T>,
    pub(crate) key: K,
    pub(crate) table_index: usize,
    pub(crate) bucket: usize,
    pub(crate) pos: usize,
}

/// A vacant entry; the table is already grown if that was needed.
pub struct VacantEntry<'a, K, V, T> {
    pub(crate) dict: &'a mut Dict<K, V, T>,
    pub(crate) key: K,
    pub(crate) hash: u64,
    pub(crate) table_index: usize,
}

impl<'a, K, V, T: DictType<K>> Entry<'a, K, V, T> {
    /// Inserts `default` if vacant; returns the value either way.
    pub fn or_insert(
        self,
        default: V,
    ) -> &'a mut V {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(default),
        }
    }

    /// Inserts the result of `default` if vacant.
    pub fn or_insert_with<F>(
        self,
        default: F,
    ) -> &'a mut V
    where
        F: FnOnce() -> V,
    {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => entry.insert(default()),
        }
    }

    /// Inserts the result of `default` applied to the key if vacant.
    pub fn or_insert_with_key<F>(
        self,
        default: F,
    ) -> &'a mut V
    where
        F: FnOnce(&K) -> V,
    {
        match self {
            Self::Occupied(entry) => entry.into_mut(),
            Self::Vacant(entry) => {
                let value = default(entry.key());

                entry.insert(value)
            }
        }
    }

    /// Inserts `V::default()` if vacant.
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    /// Modifies the value in place if occupied.
    #[must_use]
    pub fn and_modify<F>(
        self,
        f: F,
    ) -> Self
    where
        F: FnOnce(&mut V),
    {
        match self {
            Self::Occupied(mut entry) => {
                f(entry.get_mut());

                Self::Occupied(entry)
            }
            Self::Vacant(entry) => Self::Vacant(entry),
        }
    }

    /// The key this entry was created with.
    pub const fn key(&self) -> &K {
        match self {
            Self::Occupied(entry) => &entry.key,
            Self::Vacant(entry) => &entry.key,
        }
    }
}

impl<'a, K, V, T: DictType<K>> OccupiedEntry<'a, K, V, T> {
    /// The key used to look the entry up.
    pub const fn query_key(&self) -> &K {
        &self.key
    }

    /// The key used to look the entry up.
    pub const fn key(&self) -> &K {
        &self.key
    }

    /// The stored value.
    pub fn get(&self) -> &V {
        &self.dict.tables[self.table_index]
            .node_at(self.bucket, self.pos)
            .value
    }

    /// The stored value, mutably.
    pub fn get_mut(&mut self) -> &mut V {
        &mut self.dict.tables[self.table_index]
            .node_at_mut(self.bucket, self.pos)
            .value
    }

    /// Replaces the value and returns the old one.
    pub fn insert(
        &mut self,
        value: V,
    ) -> V {
        std::mem::replace(self.get_mut(), value)
    }

    /// Converts into a reference that lives as long as the dictionary borrow.
    pub fn into_mut(self) -> &'a mut V {
        let Self {
            dict,
            table_index,
            bucket,
            pos,
            ..
        } = self;

        &mut dict.tables[table_index].node_at_mut(bucket, pos).value
    }

    /// Removes the entry and returns the value.
    pub fn remove(self) -> V {
        self.remove_entry().1
    }

    /// Removes the entry and returns the stored key and value.
    pub fn remove_entry(self) -> (K, V) {
        let Self {
            dict,
            table_index,
            bucket,
            pos,
            ..
        } = self;

        let removed = dict.tables[table_index].remove_at(bucket, pos);

        dict.shrink_if_needed();

        removed
    }
}

impl<'a, K, V, T: DictType<K>> VacantEntry<'a, K, V, T> {
    /// The key that would be inserted.
    pub const fn key(&self) -> &K {
        &self.key
    }

    /// Takes the key back.
    pub fn into_key(self) -> K {
        self.key
    }

    /// Inserts the value and returns a reference to it.
    pub fn insert(
        self,
        value: V,
    ) -> &'a mut V {
        let Self {
            dict,
            key,
            hash,
            table_index,
        } = self;

        dict.tables[table_index].push_front(hash, key, value)
    }
}
