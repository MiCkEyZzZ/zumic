//! Adaptive hash map with compact and full representations.
//!
//! [`SmartHash`] starts as a small vector of key-value pairs and switches to a
//! [`HashMap`] once it grows past a threshold, lazily downgrading back to the
//! compact form when it shrinks again.

use std::{
    collections::{hash_map, HashMap},
    slice,
};

use serde::{Deserialize, Serialize};

use crate::Sds;

/// Threshold at which `SmartHash` switches from `Zip` to `Map`.
const THRESHOLD: usize = 32;

/// Internal representation of a [`SmartHash`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Repr {
    /// Compact representation using a vector of key-value pairs.
    Zip(Vec<(Sds, Sds)>),

    /// Hash table for larger volumes.
    Map(HashMap<Sds, Sds>),
}

/// Adaptive hash table that automatically switches its internal
/// representation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartHash {
    /// Active internal representation.
    repr: Repr,

    /// Whether a pending lazy downgrade from `Map` to `Zip` is scheduled.
    #[serde(skip)]
    pending_downgrade: bool,
}

impl SmartHash {
    /// Creates an empty `SmartHash` (starting in `Zip` mode).
    #[must_use]
    pub const fn new() -> Self {
        SmartHash {
            repr: Repr::Zip(Vec::new()),
            pending_downgrade: false,
        }
    }

    /// Returns the number of elements in the structure.
    #[must_use]
    pub fn len(&self) -> usize {
        match &self.repr {
            Repr::Zip(v) => v.len(),
            Repr::Map(v) => v.len(),
        }
    }

    /// Returns `true` if the structure contains no elements.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Checks whether the key is present.
    #[must_use]
    pub fn contains(
        &self,
        key: &Sds,
    ) -> bool {
        match &self.repr {
            Repr::Zip(v) => v.iter().any(|(k, _)| k == key),
            Repr::Map(m) => m.contains_key(key),
        }
    }

    /// Inserts or updates a `(key, value)` pair.
    ///
    /// When the element count exceeds the threshold, the representation is
    /// automatically switched from `Zip` to `Map`.
    pub fn insert(
        &mut self,
        key: Sds,
        value: Sds,
    ) -> bool {
        if self.pending_downgrade {
            self.do_downgrade();
        }

        match &mut self.repr {
            Repr::Zip(vec) => {
                if let Some((_, v)) = vec.iter_mut().find(|(k, _)| *k == key) {
                    *v = value;
                    return false;
                }

                vec.push((key, value));

                if vec.len() >= THRESHOLD {
                    let mut map = HashMap::with_capacity(vec.len());
                    for (k, v) in vec.drain(..) {
                        map.insert(k, v);
                    }
                    self.repr = Repr::Map(map);
                }

                true
            }
            Repr::Map(map) => {
                map.insert(key, value).is_none()
                // HashMap::insert возвращает:
                // Some(old_value) если ключ существовал
                // None если ключ новый
            }
        }
    }

    /// Returns a reference to the value associated with the key, if present.
    #[must_use]
    pub fn get(
        &self,
        key: &Sds,
    ) -> Option<&Sds> {
        match &self.repr {
            Repr::Zip(vec) => vec.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            Repr::Map(map) => map.get(key),
        }
    }

    /// Removes the value associated with the given key.
    ///
    /// Returns `true` if the key was found and the value removed. When the
    /// structure shrinks below half the threshold, a downgrade to the `Zip`
    /// representation is scheduled.
    pub fn remove(
        &mut self,
        key: &Sds,
    ) -> bool {
        let removed = match &mut self.repr {
            Repr::Zip(vec) => {
                if let Some(pos) = vec.iter().position(|(k, _)| k == key) {
                    vec.remove(pos);
                    true
                } else {
                    false
                }
            }
            Repr::Map(map) => map.remove(key).is_some(),
        };
        // Отложенный downgrade: вместо немедленного drain, сохраняем флаг,
        // который будет проверяться при следующей вставке (или GET) для
        // обновления представления.
        if removed {
            if let Repr::Map(map) = &self.repr {
                // Если размер сильно упал, и, скажем, мы ещё не проводили
                // downgrade, пометим, что он должен быть выполнен при следующей
                // операции.
                if map.len() < THRESHOLD / 2 {
                    self.pending_downgrade = true;
                }
            }
        }
        removed
    }

    /// Implements HGETALL, returning all pairs as `(String, String)`.
    #[must_use]
    pub fn get_all(&self) -> Vec<(String, String)> {
        self.entries()
            .into_iter()
            .map(|(k, v)| {
                (
                    String::from_utf8_lossy(k.as_slice()).into_owned(),
                    String::from_utf8_lossy(v.as_slice()).into_owned(),
                )
            })
            .collect()
    }

    /// Performs the actual `Map`-to-`Zip` downgrade (called lazily).
    fn do_downgrade(&mut self) {
        if let Repr::Map(mut map) = std::mem::replace(&mut self.repr, Repr::Zip(Vec::new())) {
            let mut vec = Vec::with_capacity(map.len());
            for (k, v) in map.drain() {
                vec.push((k, v));
            }
            self.repr = Repr::Zip(vec);
        }
        self.pending_downgrade = false;
    }

    /// Removes all entries.
    pub fn clear(&mut self) {
        self.repr = Repr::Zip(Vec::new());
        self.pending_downgrade = false;
    }

    /// Returns all keys (unordered).
    #[must_use]
    pub fn keys(&self) -> Vec<Sds> {
        match &self.repr {
            Repr::Zip(v) => v.iter().map(|(k, _)| k.clone()).collect(),
            Repr::Map(m) => m.keys().cloned().collect(),
        }
    }

    /// Returns all values (unordered).
    #[must_use]
    pub fn values(&self) -> Vec<Sds> {
        match &self.repr {
            Repr::Zip(v) => v.iter().map(|(_, v)| v.clone()).collect(),
            Repr::Map(m) => m.values().cloned().collect(),
        }
    }

    /// Returns all `(key, value)` pairs (unordered).
    #[must_use]
    pub fn entries(&self) -> Vec<(Sds, Sds)> {
        match &self.repr {
            Repr::Zip(v) => v.clone(),
            Repr::Map(m) => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }

    /// Returns an iterator over the key-value pairs.
    pub fn iter(&mut self) -> SmartHashIter<'_> {
        if self.pending_downgrade {
            self.do_downgrade();
        }

        match &self.repr {
            Repr::Zip(vec) => SmartHashIter::Zip(vec.iter()),
            Repr::Map(map) => SmartHashIter::Map(map.iter()),
        }
    }
}

impl Default for SmartHash {
    /// Creates an empty `SmartHash` by default.
    fn default() -> Self {
        SmartHash::new()
    }
}

impl FromIterator<(Sds, Sds)> for SmartHash {
    /// Builds a `SmartHash` from an iterator of key-value pairs.
    fn from_iter<I: IntoIterator<Item = (Sds, Sds)>>(iter: I) -> Self {
        let mut sh = SmartHash::new();
        for (k, v) in iter {
            sh.insert(k, v);
        }
        sh
    }
}

impl Extend<(Sds, Sds)> for SmartHash {
    /// Extends the hash with the key-value pairs from the iterator.
    fn extend<I: IntoIterator<Item = (Sds, Sds)>>(
        &mut self,
        iter: I,
    ) {
        for (k, v) in iter {
            self.insert(k, v);
        }
    }
}

/// Iterator over the elements of a `SmartHash`.
pub enum SmartHashIter<'a> {
    /// Iterator over the compact `Zip` representation.
    Zip(slice::Iter<'a, (Sds, Sds)>),

    /// Iterator over the `Map` representation.
    Map(hash_map::Iter<'a, Sds, Sds>),
}

impl<'a> Iterator for SmartHashIter<'a> {
    type Item = (&'a Sds, &'a Sds);

    /// Advances the iterator and returns the next key-value pair.
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            SmartHashIter::Zip(iter) => iter.next().map(|(k, v)| (k, v)),
            SmartHashIter::Map(iter) => iter.next(),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hset_hget() {
        let mut smart_hash = SmartHash::new();
        let key = Sds::from_str("key1");
        let value = Sds::from_str("value1");

        smart_hash.insert(key.clone(), value.clone());

        assert_eq!(smart_hash.get(&key), Some(&value));
    }

    #[test]
    fn test_hdel_and_empty() {
        let mut sh = SmartHash::new();
        let k = Sds::from_str("kin");
        let v = Sds::from_str("za");

        sh.insert(k.clone(), v);

        assert!(sh.remove(&k));
        assert!(!sh.contains(&k));
        assert_eq!(sh.len(), 0);
    }

    #[test]
    fn test_auto_convert_to_map_and_lazy_downgrade() {
        let mut sh = SmartHash::new();

        // Exceed the threshold to trigger conversion from Zip to Map.
        for i in 0..=THRESHOLD {
            let k = Sds::from_str(&i.to_string());
            sh.insert(k, Sds::from_str("v"));
        }

        assert!(matches!(sh.repr, Repr::Map(_)));

        // Remove all entries.
        for i in 0..=THRESHOLD {
            let k = Sds::from_str(&i.to_string());
            assert!(sh.remove(&k));
        }

        // Downgrade is still pending.
        assert!(sh.pending_downgrade);

        // The first subsequent insertion triggers the downgrade.
        sh.insert(Sds::from_str("x"), Sds::from_str("y"));

        assert!(!sh.pending_downgrade);
        assert!(matches!(sh.repr, Repr::Zip(_)));
    }

    #[test]
    fn test_iter_and_entries_order_independent() {
        let mut sh = SmartHash::new();
        let pairs = vec![
            (Sds::from_str("a"), Sds::from_str("1")),
            (Sds::from_str("b"), Sds::from_str("2")),
            (Sds::from_str("c"), Sds::from_str("3")),
        ];

        sh.extend(pairs.clone());

        let mut got: Vec<_> = sh.iter().collect();
        let mut expected: Vec<_> = pairs.iter().map(|(k, v)| (k, v)).collect();

        got.sort_by_key(|(a, _)| *a);
        expected.sort_by_key(|(a, _)| *a);

        assert_eq!(got, expected);
    }

    #[test]
    fn test_len_and_clear() {
        let mut sh = SmartHash::new();

        assert_eq!(sh.len(), 0);

        sh.insert(Sds::from_str("a"), Sds::from_str("1"));

        assert_eq!(sh.len(), 1);

        sh.clear();

        assert_eq!(sh.len(), 0);
    }

    #[test]
    fn test_keys_values_entries_hget_all() {
        let mut sh = SmartHash::new();

        sh.insert(Sds::from_str("x"), Sds::from_str("10"));
        sh.insert(Sds::from_str("y"), Sds::from_str("20"));

        let keys = sh.keys();

        assert!(keys.contains(&Sds::from_str("x")));

        let values = sh.values();

        assert!(values.contains(&Sds::from_str("20")));

        let entries = sh.entries();

        assert!(entries.iter().any(|(k, _)| k == &Sds::from_str("y")));

        let frame = sh.get_all();

        assert!(frame.iter().any(|(k, v)| k == "x" && v == "10"));
    }

    #[test]
    fn test_iter_order_independent() {
        let mut sh = SmartHash::new();
        let pairs = vec![
            (Sds::from_str("x"), Sds::from_str("10")),
            (Sds::from_str("y"), Sds::from_str("20")),
            (Sds::from_str("z"), Sds::from_str("30")),
        ];

        // Использование расширения
        sh.extend(pairs.clone());

        let mut got: Vec<_> = sh.iter().collect();

        // Сортировать по ключу для стабильности
        got.sort_by_key(|(a, _)| *a);

        let mut expected = pairs.clone();

        expected.sort_by(|(a, _), (b, _)| a.cmp(b));

        let expected_refs: Vec<_> = expected.iter().map(|(k, v)| (k, v)).collect();

        assert_eq!(got, expected_refs);
    }

    #[test]
    fn test_from_iterator() {
        let pairs = vec![
            (Sds::from_str("k1"), Sds::from_str("v1")),
            (Sds::from_str("k2"), Sds::from_str("v2")),
        ];
        let sh: SmartHash = pairs.clone().into_iter().collect();

        assert_eq!(sh.len(), 2);

        for (k, v) in pairs {
            assert_eq!(sh.get(&k), Some(&v));
        }
    }
}
