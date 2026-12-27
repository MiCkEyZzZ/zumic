//! One bucket array with chained nodes.

#![allow(dead_code)]

use std::borrow::Borrow;

use crate::database::{dict::dict_error::ResizeError, dict_trait::DictType};

pub(crate) type Link<K, V> = Option<Box<DictNode<K, V>>>;

/// A chain node.
pub struct DictNode<K, V> {
    pub(crate) key: K,
    pub(crate) value: V,
    pub(crate) next: Link<K, V>,
}

/// A power-of-two sized array of cjains.
pub struct DictTable<K, V> {
    pub(crate) table: Vec<Link<K, V>>,
    pub(crate) capacity: usize,
    pub(crate) mask: usize,
    pub(crate) len: usize,
}

impl<K, V> DictTable<K, V> {
    /// Creates a table with `capacity` buckets.
    ///
    /// # Panics
    ///
    /// Panics if `capacity` is zero or not a power of two.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self::try_new(capacity).expect("capacity must be a non-zero power of two")
    }

    /// Failable constructor: reports invalid sizes and allocation failure
    /// instead of aborting.
    ///
    /// # Errors
    pub fn try_new(capacity: usize) -> Result<Self, ResizeError> {
        if capacity == 0 || !capacity.is_power_of_two() {
            return Err(ResizeError::InvalidCapacity);
        }

        let mut table = Vec::new();

        table
            .try_reserve_exact(capacity)
            .map_err(|_| ResizeError::AllocationFailed)?;
        table.resize_with(capacity, || None);

        Ok(Self {
            table,
            capacity,
            mask: capacity - 1,
            len: 0,
        })
    }

    /// A table without buckets (the unused second table).
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            table: Vec::new(),
            capacity: 0,
            mask: 0,
            len: 0,
        }
    }

    /// Bucket index of `hash`.
    #[inline]
    #[must_use]
    pub(crate) const fn bucket_of(
        &self,
        hash: u64,
    ) -> usize {
        (hash as usize) & self.mask
    }

    /// Finds the node for `key` in the bucket of `hash`.
    #[inline]
    pub(crate) fn find<Q, T>(
        &self,
        hash: u64,
        key: &Q,
        ty: &T,
    ) -> Option<&DictNode<K, V>>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        if self.capacity == 0 {
            return None;
        }

        let mut current = self.table[self.bucket_of(hash)].as_deref();

        while let Some(node) = current {
            if ty.equals(node.key.borrow(), key) {
                return Some(node);
            }

            current = node.next.as_deref();
        }

        None
    }

    /// Mutable variant of [`find`](Self::find).
    #[inline]
    pub(crate) fn find_mut<Q, T>(
        &mut self,
        hash: u64,
        key: &Q,
        ty: &T,
    ) -> Option<&mut DictNode<K, V>>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        if self.capacity == 0 {
            return None;
        }

        let index = self.bucket_of(hash);
        let mut current = self.table[index].as_deref_mut();

        while let Some(node) = current {
            if ty.equals(node.key.borrow(), key) {
                return Some(node);
            }

            current = node.next.as_deref_mut();
        }

        None
    }

    /// Position of `key` inside the chain of `bucket`.
    pub(crate) fn position<Q, T>(
        &self,
        bucket: usize,
        key: &Q,
        ty: &T,
    ) -> Option<usize>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        let mut current = self.table.get(bucket)?.as_deref();
        let mut pos = 0;

        while let Some(node) = current {
            if ty.equals(node.key.borrow(), key) {
                return Some(pos);
            }

            pos += 1;
            current = node.next.as_deref();
        }

        None
    }

    /// The node at `pos` in the chain of `bucket`.
    ///
    /// # Panics
    ///
    /// Panics if the position does not exist; callers obtain it from a lookup
    /// made while holding `&mut Dict`, so it cannot go stale.
    pub(crate) fn node_at(
        &self,
        bucket: usize,
        pos: usize,
    ) -> &DictNode<K, V> {
        let mut node = self.table[bucket]
            .as_deref()
            .expect("entry position must exist");

        for _ in 0..pos {
            node = node.next.as_deref().expect("entry position must exist");
        }

        node
    }

    /// Mutable variant of [`node_at`](Self::node_at).
    pub(crate) fn node_at_mut(
        &mut self,
        bucket: usize,
        pos: usize,
    ) -> &mut DictNode<K, V> {
        let mut node = self.table[bucket]
            .as_deref_mut()
            .expect("entry position must exist");

        for _ in 0..pos {
            node = node.next.as_deref_mut().expect("entry position must exist");
        }

        node
    }

    /// Links a new node at the head of its chain in O(1) (as Redis does).
    /// The caller guarantees that the key is not present.
    pub(crate) fn push_front(
        &mut self,
        hash: u64,
        key: K,
        value: V,
    ) -> &mut V {
        let index = self.bucket_of(hash);
        let next = self.table[index].take();
        let node = self.table[index].insert(Box::new(DictNode { key, value, next }));

        self.len += 1;

        &mut node.value
    }

    /// Removes the node for `key`.
    pub(crate) fn remove<Q, T>(
        &mut self,
        hash: u64,
        key: &Q,
        ty: &T,
    ) -> Option<(K, V)>
    where
        K: Borrow<Q>,
        T: DictType<Q>,
        Q: ?Sized,
    {
        if self.capacity == 0 {
            return None;
        }

        let index = self.bucket_of(hash);
        let mut link = &mut self.table[index];

        while link
            .as_ref()
            .is_some_and(|node| !ty.equals(node.key.borrow(), key))
        {
            link = &mut link.as_mut()?.next;
        }

        let mut node = link.take()?;

        *link = node.next.take();
        self.len -= 1;

        let DictNode { key, value, .. } = *node;

        Some((key, value))
    }

    /// Removes the node at `pos` in the chain of `bucket`.
    pub(crate) fn remove_at(
        &mut self,
        bucket: usize,
        pos: usize,
    ) -> (K, V) {
        let mut link = &mut self.table[bucket];

        for _ in 0..pos {
            link = &mut link.as_mut().expect("entry position must exist").next;
        }

        let mut node = link.take().expect("entry position must exist");

        *link = node.next.take();
        self.len -= 1;

        let DictNode { key, value, .. } = *node;

        (key, value)
    }

    /// Keeps only the entries for which `f` returns `true`.
    pub(crate) fn retain<F>(
        &mut self,
        f: &mut F,
    ) where
        F: FnMut(&K, &mut V) -> bool,
    {
        for slot in &mut self.table {
            let mut chain = slot.take();
            let mut kept: Link<K, V> = None;

            while let Some(mut node) = chain {
                chain = node.next.take();

                if f(&node.key, &mut node.value) {
                    node.next = kept.take();
                    kept = Some(node);
                } else {
                    self.len -= 1;
                }
            }

            *slot = kept;
        }
    }

    /// Length of the chain in `bucket`.
    pub(crate) fn chain_len(
        &self,
        bucket: usize,
    ) -> usize {
        let mut count = 0;
        let mut current = self.table[bucket].as_deref();

        while let Some(node) = current {
            count += 1;
            current = node.next.as_deref();
        }

        count
    }

    /// Calls `f` for every entry of `bucket`.
    pub(crate) fn visit_bucket<F>(
        &self,
        bucket: usize,
        f: &mut F,
    ) where
        F: FnMut(&K, &V),
    {
        let mut current = self.table[bucket].as_deref();

        while let Some(node) = current {
            f(&node.key, &node.value);
            current = node.next.as_deref();
        }
    }
}

impl<K: Clone, V: Clone> Clone for DictTable<K, V> {
    fn clone(&self) -> Self {
        let table = self
            .table
            .iter()
            .map(|slot| {
                // Collect the chain, then relink back to front to keep the
                // order without recursion.
                let mut items = Vec::new();
                let mut current = slot.as_deref();

                while let Some(node) = current {
                    items.push((node.key.clone(), node.value.clone()));
                    current = node.next.as_deref();
                }

                let mut link: Link<K, V> = None;

                for (key, value) in items.into_iter().rev() {
                    link = Some(Box::new(DictNode {
                        key,
                        value,
                        next: link,
                    }));
                }

                link
            })
            .collect();

        Self {
            table,
            capacity: self.capacity,
            mask: self.mask,
            len: self.len,
        }
    }
}

impl<K, V> Drop for DictTable<K, V> {
    fn drop(&mut self) {
        for slot in &mut self.table {
            let mut chain = slot.take();

            while let Some(mut node) = chain {
                chain = node.next.take();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::dict::dict_error::ResizeError;

    #[test]
    fn test_try_new_rejects_invalid_capacity() {
        assert_eq!(
            DictTable::<u8, u8>::try_new(0).err(),
            Some(ResizeError::InvalidCapacity)
        );
        assert_eq!(
            DictTable::<u8, u8>::try_new(6).err(),
            Some(ResizeError::InvalidCapacity)
        );
        assert!(DictTable::<u8, u8>::try_new(8).is_ok());
    }

    #[test]
    fn test_try_new_reports_allocation_failure() {
        let huge = 1usize << (usize::BITS - 2);

        assert_eq!(
            DictTable::<u64, u64>::try_new(huge).err(),
            Some(ResizeError::AllocationFailed)
        );
    }

    #[test]
    fn test_dropping_a_very_long_chain_does_not_overflow_the_stack() {
        // A recursive drop needs one frame per node and would overflow this
        // deliberately small stack.
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let mut table: DictTable<u64, u64> = DictTable::new(1);

                for i in 0..200_000u64 {
                    table.push_front(0, i, i);
                }

                assert_eq!(table.len, 200_000);
                assert_eq!(table.chain_len(0), 200_000);

                drop(table);
            })
            .unwrap();

        handle.join().unwrap();
    }

    #[test]
    fn test_cloning_a_long_chain_does_not_recurse() {
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let mut table: DictTable<u64, u64> = DictTable::new(1);

                for i in 0..50_000u64 {
                    table.push_front(0, i, i);
                }

                let copy = table.clone();

                assert_eq!(copy.len, 50_000);
                assert_eq!(copy.chain_len(0), 50_000);
            })
            .unwrap();

        handle.join().unwrap();
    }
}
