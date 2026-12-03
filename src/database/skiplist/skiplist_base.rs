//! Core skip list implementation.
//!
//! Provides the ordered [`SkipList`] with node links, insertion, search,
//! removal, and serde support used by the other skip list variants.

use std::{
    fmt::Debug,
    marker::PhantomData,
    ptr::{self, NonNull},
};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ValidationError;
use crate::validate;

/// Maximum number of forward-link levels supported by a node.
const MAX_LEVEL: usize = 16;

/// Probability threshold used when generating a node's level.
const P: u32 = 0x4000;

/// Bit mask used to select the random level promotion value.
const MASK: u32 = 0xFFFF;

/// A link to a node in the skip list.
type Link<K, V> = Option<NonNull<Node<K, V>>>;

/// A node stored in a [`SkipList`].
// Сейчас Node огромный
// на 64-бита Option<NonNull<T>> = 8 байта ≈ forward = 16 * 8 = 128 байт
// key/value/backward ≈ 32–48 байта Node ≈ 160–200 байта
// это жестко для cache line = 64 байта, каждый узел = 3 cache line
#[derive(Debug)]
pub struct Node<K, V> {
    key: K,
    value: V,
    forward: [Link<K, V>; MAX_LEVEL],
    backward: Link<K, V>,
}

/// An ordered skip list mapping unique keys to values.
#[derive(Debug)]
pub struct SkipList<K, V> {
    /// Pointer to the sentinel head node
    head: NonNull<Node<K, V>>,

    /// Highest currently active forward-link level
    level: usize,

    /// Number of key-value entries in the list, excluding the head node.
    length: usize,
}

/// An iterator over a [`SkipList`] in ascending key order.
pub struct SkipListIter<'a, K, V> {
    /// Pointer to the next node to yield
    current: Link<K, V>,

    /// Associates the iterator with the lifetime of the borrowed nodes.
    _marker: PhantomData<&'a Node<K, V>>,
}

/// An iterator over a [`SkipList`] in descending key order.
pub struct ReverseIter<'a, K, V> {
    /// Pointer to the next node to yield
    current: Link<K, V>,

    /// Pointer to the sentinel head node, used to detect the end of traversal
    head: *const Node<K, V>,

    /// Associates the iterator with the lifetime of the borrowed nodes
    _marker: PhantomData<&'a Node<K, V>>,
}

/// An iterator over a half-open key range in a [`SkipList`].
pub struct RangeIter<'a, K, V> {
    /// Pointer to the next candidate node
    current: Link<K, V>,

    /// Exclusive upper bound of the range
    end: Option<&'a K>,

    /// Associates the iterator with the lifetime of the borrowed nodes
    _marker: PhantomData<&'a Node<K, V>>,
}

impl<K, V> Node<K, V> {
    /// Allocates a new node with the specified key and value.
    fn new(
        key: K,
        value: V,
    ) -> Box<Self> {
        let forward = [None; MAX_LEVEL];

        Box::new(Node {
            key,
            value,
            forward,
            backward: None,
        })
    }

    /// Returns a shared reference to the node's key.
    pub const fn key(&self) -> &K {
        &self.key
    }

    /// Returns a shared reference to the node's value.
    pub const fn value(&self) -> &V {
        &self.value
    }
}

impl<K, V> SkipList<K, V>
where
    K: Ord + Clone + Default + Debug,
    V: Clone + Debug + Default,
{
    /// Creates an empty skip list.
    #[must_use]
    pub fn new() -> Self {
        let head = Box::new(Node::head());

        Self {
            #[allow(unknown_lints, clippy::nonnull_unchecked_on_box_ptr)]
            head: unsafe { NonNull::new_unchecked(Box::into_raw(head)) },
            level: 1,
            length: 0,
        }
    }

    /// Generates a random level for a newly inserted node.
    #[inline]
    fn random_level() -> usize {
        let mut lvl = 1;

        while lvl < MAX_LEVEL && (fastrand::u32(..) & MASK) < P {
            lvl += 1;
        }

        lvl
    }

    /// Finds the predecessor node for each active level.
    #[inline]
    unsafe fn find_update(
        &self,
        key: &K,
    ) -> [*mut Node<K, V>; MAX_LEVEL] {
        let mut update = [std::ptr::null_mut(); MAX_LEVEL];
        let mut current = self.head.as_ptr();

        for i in (0..self.level).rev() {
            while let Some(next) = (*current).forward[i] {
                if (*next.as_ptr()).key < *key {
                    current = next.as_ptr();
                } else {
                    break;
                }
            }
            update[i] = current;
        }

        update
    }

    #[allow(clippy::needless_range_loop)]
    /// Inserts a key-value pair into the list.
    pub fn insert(
        &mut self,
        key: K,
        value: V,
    ) {
        unsafe {
            let mut update = self.find_update(&key);

            // Проверяем наличие узла с тем же ключом в уровне 0.
            if let Some(node) = (&(*update[0]).forward)[0] {
                if (*node.as_ptr()).key == key {
                    (*node.as_ptr()).value = value;
                    return;
                }
            }

            let lvl = Self::random_level();

            if lvl > self.level {
                for i in self.level..lvl {
                    update[i] = self.head.as_ptr();
                }

                self.level = lvl;
            }

            let new_node = Node::new(key, value);
            #[allow(unknown_lints, clippy::nonnull_unchecked_on_box_ptr)]
            let new_ptr = NonNull::new_unchecked(Box::into_raw(new_node));

            for i in 0..lvl {
                (*new_ptr.as_ptr()).forward[i] = (*update[i]).forward[i];
                (*update[i]).forward[i] = Some(new_ptr);
            }

            (*new_ptr.as_ptr()).backward = NonNull::new(update[0]);

            if let Some(next) = (*new_ptr.as_ptr()).forward[0] {
                (*next.as_ptr()).backward = Some(new_ptr);
            }

            self.length += 1;
        }
    }

    /// Returns a shared reference to the value associated with `key`.
    pub fn search(
        &self,
        key: &K,
    ) -> Option<&V> {
        unsafe {
            let mut current = self.head.as_ptr();

            for i in (0..self.level).rev() {
                while let Some(next) = (*current).forward[i] {
                    if (*next.as_ptr()).key < *key {
                        current = next.as_ptr();
                    } else {
                        break;
                    }
                }
            }

            if let Some(node) = (*current).forward[0] {
                if (*node.as_ptr()).key == *key {
                    return Some(&(*node.as_ptr()).value);
                }
            }
        }

        None
    }

    /// Returns a mutable reference to the value associated with `key`.
    pub fn search_mut(
        &mut self,
        key: &K,
    ) -> Option<&mut V> {
        unsafe {
            let update = self.find_update(key);
            if let Some(node_ptr) = (&(*update[0]).forward)[0] {
                let node_ref = node_ptr.as_ptr();
                if (*node_ref).key == *key {
                    return Some(&mut (*node_ref).value);
                }
            }
        }
        None
    }

    /// Removes the entry associated with `key`.
    #[allow(clippy::needless_range_loop)]
    pub fn remove(
        &mut self,
        key: &K,
    ) -> Option<V> {
        unsafe {
            let update = self.find_update(key);

            // есть ли на уровне 0 следующий узел?
            if let Some(node) = (*update[0]).forward[0] {
                if (*node.as_ptr()).key == *key {
                    // перепривязываем forward для всех уровней
                    for i in 0..self.level {
                        if (*update[i]).forward[i] == Some(node) {
                            (*update[i]).forward[i] = (*node.as_ptr()).forward[i];
                        }
                    }

                    // фикс backward у следующего узла (если есть)
                    if let Some(next) = (*node.as_ptr()).forward[0] {
                        (*next.as_ptr()).backward = (*node.as_ptr()).backward;
                    }

                    // понижаем уровень списка если нужно
                    while self.level > 1 && (*self.head.as_ptr()).forward[self.level - 1].is_none()
                    {
                        self.level -= 1;
                    }

                    self.length -= 1;

                    // забираем владение над узлом и возвращаем value (move)
                    let boxed = Box::from_raw(node.as_ptr());
                    return Some(boxed.value);
                }
            }
        }

        None
    }

    /// Returns the number of entries in the list.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.length
    }

    /// Returns an iterator over the entries in ascending key order.
    #[must_use]
    pub const fn iter(&self) -> SkipListIter<'_, K, V> {
        unsafe {
            SkipListIter {
                current: self.head.as_ref().forward[0],
                _marker: PhantomData,
            }
        }
    }

    /// Returns an iterator over the entries in descending key order.
    #[must_use]
    pub fn iter_rev(&self) -> ReverseIter<'_, K, V> {
        ReverseIter {
            current: self.last_node(),
            head: self.head.as_ptr(),
            _marker: PhantomData,
        }
    }

    /// Returns an iterator over the half-open key range `[start, end)`.
    pub fn range<'a>(
        &'a self,
        start: &K,
        end: &'a K,
    ) -> RangeIter<'a, K, V> {
        unsafe {
            let mut current = self.head.as_ref();

            for i in (0..self.level).rev() {
                while let Some(next) = current.forward[i] {
                    let next_ref = next.as_ref();
                    if &next_ref.key < start {
                        current = next_ref;
                    } else {
                        break;
                    }
                }
            }

            let start_ptr = current.forward[0];

            RangeIter {
                current: start_ptr,
                end: Some(end),
                _marker: PhantomData,
            }
        }
    }

    /// Returns `true` if the list contains the specified key.
    pub fn contains(
        &self,
        key: &K,
    ) -> bool {
        self.search(key).is_some()
    }

    /// Returns `true` if the list contains no entries.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// Removes all entries from the list.
    pub fn clear(&mut self) {
        unsafe {
            let mut current = self.head.as_ref().forward[0];

            while let Some(node) = current {
                current = node.as_ref().forward[0];
                drop(Box::from_raw(node.as_ptr()));
            }

            let head = self.head.as_mut();

            for slot in &mut head.forward {
                *slot = None;
            }

            head.backward = None;

            self.level = 1;
            self.length = 0;
        }
    }

    /// Returns the first entry in the list.
    #[must_use]
    pub fn first(&self) -> Option<(&K, &V)> {
        unsafe {
            (*self.head.as_ptr()).forward[0].map(|node| {
                let n = node.as_ref();
                (&n.key, &n.value)
            })
        }
    }

    /// Returns the last entry in the list.
    #[must_use]
    pub fn last(&self) -> Option<(&K, &V)> {
        unsafe {
            let mut current = self.head.as_ptr();

            for i in (0..self.level).rev() {
                while let Some(next) = (*current).forward[i] {
                    current = next.as_ptr();
                }
            }

            if ptr::eq(current, self.head.as_ptr()) {
                None
            } else {
                let node = &*current;
                Some((&node.key, &node.value))
            }
        }
    }

    /// Returns a non-null pointer to the last data node.
    #[must_use]
    pub fn last_node(&self) -> Option<NonNull<Node<K, V>>> {
        unsafe {
            let mut current = self.head;

            for i in (0..self.level).rev() {
                while let Some(next) = current.as_ref().forward[i] {
                    current = next;
                }
            }

            if current == self.head {
                None
            } else {
                Some(current)
            }
        }
    }

    /// Validates the ordering and entry count of the list.
    ///
    /// # Errors
    ///
    /// - [`ValidationError`] if:
    ///   - A key is not strictly greater than the preceding key.
    ///   - The number of nodes reachable through level zero differs from the
    ///     stored entry count.
    ///   - A node's forward-link array exceeds [`MAX_LEVEL`]
    pub fn validate_invariants(&self) -> Result<(), ValidationError> {
        unsafe {
            let mut count = 0;
            let mut current = self.head.as_ref().forward[0];

            let mut prev_key: Option<&K> = None;

            while let Some(ptr) = current {
                let node = ptr.as_ref();

                validate!(
                    node.forward.len() <= MAX_LEVEL,
                    ValidationError::InvalidLevel {
                        node_level: node.forward.len(),
                        max_level: MAX_LEVEL
                    }
                );

                if let Some(prev) = prev_key {
                    validate!(
                        prev < &node.key,
                        ValidationError::SortOrderViolation {
                            message: format!("{:?} >= {:?}", prev, node.key)
                        }
                    );
                }

                prev_key = Some(&node.key);

                count += 1;

                current = node.forward[0];
            }

            validate!(
                count == self.length,
                ValidationError::LengthMismatch {
                    expected: self.length,
                    actual: count
                }
            );
        }

        Ok(())
    }
}

impl<K: Default, V: Default> Node<K, V> {
    /// Creates the sentinel head node used by a skip list.
    fn head() -> Self {
        Self {
            key: K::default(),
            value: V::default(),
            forward: [None; MAX_LEVEL],
            backward: None,
        }
    }
}

impl<K, V> Default for SkipList<K, V>
where
    K: Ord + Clone + Default + Debug,
    V: Clone + Debug + Default,
{
    /// Creates an empty skip list.
    fn default() -> Self {
        Self::new()
    }
}

impl<'a, K, V> IntoIterator for &'a SkipList<K, V>
where
    K: Ord + Clone + Default + Debug,
    V: Clone + Debug + Default,
{
    /// The key-value reference pair yielded by the iterator.
    type Item = (&'a K, &'a V);

    /// The iterator type used for borrowed skip lists.
    type IntoIter = SkipListIter<'a, K, V>;

    /// Creates an iterator over the list in ascending key order.
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, K, V> Iterator for SkipListIter<'a, K, V> {
    /// A reference to a key-value pair in the list.
    type Item = (&'a K, &'a V);

    /// Advances the iterator and returns the next entry.
    fn next(&mut self) -> Option<Self::Item> {
        unsafe {
            let node_ptr = self.current?;
            let node = node_ptr.as_ref();

            self.current = node.forward[0];

            Some((&node.key, &node.value))
        }
    }
}

impl<'a, K, V> Iterator for ReverseIter<'a, K, V> {
    /// A reference to a key-value pair in the list.
    type Item = (&'a K, &'a V);

    /// Advances the iterator and returns the preceding entry.
    fn next(&mut self) -> Option<Self::Item> {
        unsafe {
            let node_ptr = self.current?;

            if std::ptr::eq(node_ptr.as_ptr(), self.head) {
                return None;
            }

            let node = node_ptr.as_ref();

            self.current = node.backward;

            Some((&node.key, &node.value))
        }
    }
}

impl<'a, K, V> Iterator for RangeIter<'a, K, V>
where
    K: Ord + Clone,
    V: Clone,
{
    /// A reference to a key-value pair within the requested range.
    type Item = (&'a K, &'a V);

    /// Advances the iterator and returns the next entry in the range.
    fn next(&mut self) -> Option<Self::Item> {
        unsafe {
            if let Some(node_ptr) = self.current {
                let node = node_ptr.as_ref();
                if let Some(end_key) = self.end {
                    if &node.key >= end_key {
                        return None;
                    }
                }
                self.current = node.forward[0];
                Some((&node.key, &node.value))
            } else {
                None
            }
        }
    }
}

impl<K, V> Serialize for SkipList<K, V>
where
    K: Serialize + Ord + Clone + Default + Debug,
    V: Serialize + Clone + Default + Debug,
{
    /// Serializes the list as an ordered sequence of key-value pairs.
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let vec: Vec<(K, V)> = self.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        vec.serialize(serializer)
    }
}

impl<'de, K, V> Deserialize<'de> for SkipList<K, V>
where
    K: Deserialize<'de> + Ord + Clone + Default + Debug,
    V: Deserialize<'de> + Clone + Default + Debug,
{
    /// Deserializes a sequence of key-value pairs into a skip list.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let vec: Vec<(K, V)> = Vec::deserialize(deserializer)?;
        let mut list = SkipList::new();
        for (k, v) in vec {
            list.insert(k, v);
        }
        Ok(list)
    }
}

impl<K, V> Drop for SkipList<K, V> {
    /// Deallocates all data nodes and the sentinel head node.
    fn drop(&mut self) {
        // SAFETY: The list owns the head and all nodes reachable from its
        // level-zero forward chain. The next pointer is read before the
        // current node is deallocated.
        unsafe {
            let mut current = (*self.head.as_ptr()).forward[0];

            while let Some(node) = current {
                // Advance before freeing the current allocation.
                current = node.as_ref().forward[0];

                drop(Box::from_raw(node.as_ptr()));
            }

            drop(Box::from_raw(self.head.as_ptr()));
        }
    }
}

impl<K, V> PartialEq for SkipList<K, V>
where
    K: PartialEq + Ord + Clone + Default + Debug,
    V: PartialEq + Clone + Debug + Default,
{
    /// Compares two lists by their ordered key-value entries.
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        if self.len() != other.len() {
            return false;
        }

        let mut a = unsafe { self.head.as_ref().forward[0] };
        let mut b = unsafe { other.head.as_ref().forward[0] };

        unsafe {
            loop {
                match (a, b) {
                    (Some(a_ptr), Some(b_ptr)) => {
                        let a_node = a_ptr.as_ref();
                        let b_node = b_ptr.as_ref();

                        if a_node.key != b_node.key || a_node.value != b_node.value {
                            return false;
                        }

                        a = a_node.forward[0];
                        b = b_node.forward[0];
                    }
                    (None, None) => return true,
                    _ => return false,
                }
            }
        }
    }
}

impl<K, V> Clone for SkipList<K, V>
where
    K: Ord + Clone + Default + Debug,
    V: Clone + Debug + Default,
{
    /// Creates an independent copy of the list.
    fn clone(&self) -> Self {
        let mut new = SkipList::new();

        for (k, v) in self {
            new.insert(k.clone(), v.clone());
        }

        new
    }
}

// SAFETY: The list exclusively owns its nodes. Moving the list between
// threads is safe when its key and value types are Send.
unsafe impl<K: Send, V: Send> Send for SkipList<K, V> {}

// SAFETY: Shared access to the list exposes only shared references to keys
// and values. Mutation requires exclusive access through `&mut self`.
unsafe impl<K: Sync, V: Sync> Sync for SkipList<K, V> {}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn make_list(data: &[(i32, i32)]) -> SkipList<i32, i32> {
        let mut sl = SkipList::new();
        for (k, v) in data {
            sl.insert(*k, *v);
        }
        sl
    }

    #[test]
    fn test_new_and_basic_properties() {
        let sl: SkipList<i32, i32> = SkipList::new();

        assert_eq!(sl.len(), 0);
        assert!(sl.is_empty());
        assert!(sl.first().is_none());
        assert!(sl.last().is_none());
        assert!(!sl.contains(&1));
    }

    #[test]
    fn test_insert_and_search() {
        let mut sl = SkipList::new();

        sl.insert(10, 100);
        sl.insert(20, 200);
        sl.insert(30, 300);

        assert_eq!(sl.len(), 3);
        assert_eq!(sl.search(&10), Some(&100));
        assert_eq!(sl.search(&20), Some(&200));
        assert_eq!(sl.search(&30), Some(&300));
        assert_eq!(sl.search(&40), None);
    }

    #[test]
    fn test_insert_overwrite() {
        let mut sl = SkipList::new();

        sl.insert(10, 100);
        sl.insert(10, 999);

        assert_eq!(sl.len(), 1);
        assert_eq!(sl.search(&10), Some(&999));
    }

    #[test]
    fn test_remove_existing() {
        let mut sl = make_list(&[(1, 10), (2, 20), (3, 30)]);

        assert_eq!(sl.remove(&2), Some(20));
        assert_eq!(sl.len(), 2);
        assert_eq!(sl.search(&2), None);
        assert!(sl.contains(&1));
        assert!(sl.contains(&3));
    }

    #[test]
    fn test_remove_non_existing() {
        let mut sl = make_list(&[(1, 10), (2, 20)]);

        assert_eq!(sl.remove(&3), None);
        assert_eq!(sl.len(), 2);
    }

    #[test]
    fn test_first_last() {
        let sl = make_list(&[(10, 100), (20, 200), (30, 300)]);

        assert_eq!(sl.first(), Some((&10, &100)));
        assert_eq!(sl.last(), Some((&30, &300)));
    }

    #[test]
    fn test_iter_order() {
        let sl = make_list(&[(3, 30), (1, 10), (2, 20)]);
        let collected: Vec<_> = sl.iter().map(|(k, _)| *k).collect();

        assert_eq!(collected, vec![1, 2, 3]);
    }

    #[test]
    fn test_reverse_iter_order() {
        let sl = make_list(&[(1, 10), (2, 20), (3, 30)]);
        let collected: Vec<_> = sl.iter_rev().map(|(k, _)| *k).collect();

        assert_eq!(collected, vec![3, 2, 1]);
    }

    #[test]
    fn test_range() {
        let sl = make_list(&[(1, 10), (2, 20), (3, 30), (4, 40), (5, 50)]);
        let collected: Vec<_> = sl.range(&2, &5).map(|(k, _)| *k).collect();

        assert_eq!(collected, vec![2, 3, 4]);
    }

    #[test]
    fn test_clear() {
        let mut sl = make_list(&[(1, 10), (2, 20), (3, 30)]);

        sl.clear();

        assert_eq!(sl.len(), 0);
        assert!(sl.is_empty());
        assert!(sl.first().is_none());
    }

    #[test]
    fn test_clone() {
        let sl1 = make_list(&[(1, 10), (2, 20), (3, 30)]);
        let sl2 = sl1.clone();

        assert_eq!(sl1, sl2);
    }

    #[test]
    fn test_partial_eq() {
        let sl1 = make_list(&[(1, 10), (2, 20)]);
        let sl2 = make_list(&[(1, 10), (2, 20)]);
        let sl3 = make_list(&[(1, 10), (3, 30)]);

        assert_eq!(sl1, sl2);
        assert_ne!(sl1, sl3);
    }

    #[test]
    fn test_search_mut() {
        let mut sl = make_list(&[(1, 10), (2, 20)]);

        if let Some(v) = sl.search_mut(&2) {
            *v = 999;
        }

        assert_eq!(sl.search(&2), Some(&999));
    }

    #[test]
    fn test_against_btreemap() {
        let mut sl = SkipList::new();
        let mut map = BTreeMap::new();

        for i in 0..1000 {
            sl.insert(i, i * 10);
            map.insert(i, i * 10);
        }

        for i in 0..1000 {
            assert_eq!(sl.search(&i), map.get(&i));
        }

        let sl_keys: Vec<_> = sl.iter().map(|(k, _)| *k).collect();
        let map_keys: Vec<_> = map.keys().copied().collect();

        assert_eq!(sl_keys, map_keys);
    }

    #[test]
    fn test_random_ops_against_btreemap() {
        let mut sl = SkipList::new();
        let mut map = BTreeMap::new();
        let mut rng = fastrand::Rng::with_seed(0x5A17_2026);

        for _ in 0..10_000 {
            let k = rng.i32(0..200);

            match rng.u8(..3) {
                0 => {
                    let v = rng.i32(..);
                    sl.insert(k, v);
                    map.insert(k, v);
                }
                1 => assert_eq!(sl.remove(&k), map.remove(&k)),
                _ => assert_eq!(sl.search(&k), map.get(&k)),
            }

            if rng.u8(..64) == 0 {
                sl.validate_invariants().unwrap();
            }
        }

        sl.validate_invariants().unwrap();
        assert_eq!(sl.len(), map.len());
    }
}
