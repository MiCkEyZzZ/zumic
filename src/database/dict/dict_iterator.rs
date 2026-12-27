//! Iterators over a dictionary (both tables, so they are correct during a
//! rehash).

#![allow(dead_code)]

use crate::{
    database::{
        dict_table::{DictNode, DictTable, Link},
        dict_trait::DictType,
    },
    Dict,
};

/// Shared iterator: `(&K, &V)`.
pub struct DictIter<'a, K, V> {
    pub(crate) tables: [&'a DictTable<K, V>; 2],
    pub(crate) table_index: usize,
    pub(crate) bucket_index: usize,
    pub(crate) current: Option<&'a DictNode<K, V>>,
    pub(crate) remaining: usize,
}

/// Mutable iterator: `(&K, &mut V)`.
pub struct DictIterMut<'a, K, V> {
    pub(crate) tables: [std::slice::IterMut<'a, Link<K, V>>; 2],
    pub(crate) table_index: usize,
    pub(crate) current: Option<&'a mut DictNode<K, V>>,
    pub(crate) remaining: usize,
}

/// Owning iterator: `(K, V)`.
pub struct DictIntoIter<K, V> {
    pub(crate) buckets: [std::vec::IntoIter<Link<K, V>>; 2],
    pub(crate) table_index: usize,
    pub(crate) current: Link<K, V>,
    pub(crate) remaining: usize,
}

impl<'a, K, V> Iterator for DictIter<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(node) = self.current {
                self.current = node.next.as_deref();

                debug_assert!(self.remaining > 0);

                self.remaining -= 1;

                return Some((&node.key, &node.value));
            }

            if self.table_index >= self.tables.len() {
                return None;
            }

            let table = self.tables[self.table_index];

            if self.bucket_index >= table.capacity {
                self.table_index += 1;
                self.bucket_index = 0;

                continue;
            }

            self.current = table.table[self.bucket_index].as_deref();
            self.bucket_index += 1;
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<'a, K, V> Iterator for DictIterMut<'a, K, V> {
    type Item = (&'a K, &'a mut V);

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }

        loop {
            if let Some(node) = self.current.take() {
                let DictNode { key, value, next } = node;

                self.current = next.as_deref_mut();
                self.remaining -= 1;

                return Some((&*key, value));
            }

            if self.table_index >= self.tables.len() {
                return None;
            }

            match self.tables[self.table_index].next() {
                Some(bucket) => self.current = bucket.as_deref_mut(),
                None => self.table_index += 1,
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<K, V> DictIntoIter<K, V> {
    pub(crate) fn from_tables(tables: [DictTable<K, V>; 2]) -> Self {
        let [mut old_table, mut new_table] = tables;
        let remaining = old_table.len + new_table.len;

        Self {
            buckets: [
                std::mem::take(&mut old_table.table).into_iter(),
                std::mem::take(&mut new_table.table).into_iter(),
            ],
            table_index: 0,
            current: None,
            remaining,
        }
    }
}

impl<K, V> Iterator for DictIntoIter<K, V> {
    type Item = (K, V);

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining == 0 {
            return None;
        }

        loop {
            if let Some(node) = self.current.take() {
                let DictNode { key, value, next } = *node;

                self.current = next;
                self.remaining -= 1;

                return Some((key, value));
            }

            if self.table_index >= self.buckets.len() {
                return None;
            }

            match self.buckets[self.table_index].next() {
                Some(bucket) => self.current = bucket,
                None => self.table_index += 1,
            }
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.remaining, Some(self.remaining))
    }
}

impl<K, V> Drop for DictIntoIter<K, V> {
    fn drop(&mut self) {
        // Drop the remaining entries one by one, never a whole chain at once.
        while self.next().is_some() {}
    }
}

impl<K, V, T> Dict<K, V, T> {
    /// Iterator over `(&K, &V)`.
    #[must_use]
    pub const fn iter(&self) -> DictIter<'_, K, V> {
        DictIter {
            tables: [&self.tables[0], &self.tables[1]],
            table_index: 0,
            bucket_index: 0,
            current: None,
            remaining: self.len(),
        }
    }

    /// Iterator over `(&K, &mut V)`.
    pub fn iter_mut(&mut self) -> DictIterMut<'_, K, V> {
        let remaining = self.len();
        let [old_table, new_table] = &mut self.tables;

        DictIterMut {
            tables: [old_table.table.iter_mut(), new_table.table.iter_mut()],
            table_index: 0,
            current: None,
            remaining,
        }
    }

    /// Iterator over the keys.
    pub fn keys(&self) -> impl Iterator<Item = &K> + '_ {
        self.iter().map(|(key, _)| key)
    }

    /// Iterator over the values.
    pub fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.iter().map(|(_, value)| value)
    }

    /// Iterator over the values, mutably.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> + '_ {
        self.iter_mut().map(|(_, value)| value)
    }

    /// Takes every entry out, leaving the dictionary empty immediately.
    pub fn drain(&mut self) -> DictIntoIter<K, V> {
        let tables = std::mem::replace(
            &mut self.tables,
            [DictTable::new(self.config.min_capacity), DictTable::empty()],
        );

        self.rehashidx = -1;

        DictIntoIter::from_tables(tables)
    }
}

impl<K, V, T> IntoIterator for Dict<K, V, T> {
    type Item = (K, V);
    type IntoIter = DictIntoIter<K, V>;

    fn into_iter(mut self) -> Self::IntoIter {
        let tables = std::mem::replace(&mut self.tables, [DictTable::empty(), DictTable::empty()]);

        DictIntoIter::from_tables(tables)
    }
}

impl<'a, K, V, T> IntoIterator for &'a Dict<K, V, T> {
    type Item = (&'a K, &'a V);
    type IntoIter = DictIter<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V, T> IntoIterator for &'a mut Dict<K, V, T> {
    type Item = (&'a K, &'a mut V);
    type IntoIter = DictIterMut<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<K, V, T> FromIterator<(K, V)> for Dict<K, V, T>
where
    T: DictType<K> + Default,
{
    fn from_iter<I>(iter: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
    {
        let mut dict = Self::default();

        dict.extend(iter);

        dict
    }
}

impl<K, V> ExactSizeIterator for DictIter<'_, K, V> {}
impl<K, V> std::iter::FusedIterator for DictIter<'_, K, V> {}
impl<K, V> ExactSizeIterator for DictIterMut<'_, K, V> {}
impl<K, V> std::iter::FusedIterator for DictIterMut<'_, K, V> {}
impl<K, V> ExactSizeIterator for DictIntoIter<K, V> {}
impl<K, V> std::iter::FusedIterator for DictIntoIter<K, V> {}
