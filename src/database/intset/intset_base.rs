//! Adaptive set of unique integers.
//!
//! Stores values in sorted vectors of `i16`, `i32`, or `i64` and upgrades the
//! storage width automatically as larger values are inserted. Supports
//! membership tests, insertion, removal, and ordered iteration.

/// Internal value encoding used by an [`IntSet`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    /// Values are stored as `i16`.
    Int16,

    /// Values are stored as `i32`.
    Int32,

    /// Values are stored as `i64`.
    Int64,
}

/// Iterator over all elements of an [`IntSet`].
pub enum IntSetIter<'a> {
    /// Iterates over `i16` storage.
    Int16(std::slice::Iter<'a, i16>),

    /// Iterates over `i32` storage.
    Int32(std::slice::Iter<'a, i32>),

    /// Iterates over `i64` storage.
    Int64(std::slice::Iter<'a, i64>),
}

/// Iterator over an inclusive `[start, end]` element range of an [`IntSet`].
pub enum IntSetRangeIter<'a> {
    /// Iterates over `i16` storage.
    Int16(std::slice::Iter<'a, i16>),

    /// Iterates over `i32` storage.
    Int32(std::slice::Iter<'a, i32>),

    /// Iterates over `i64` storage.
    Int64(std::slice::Iter<'a, i64>),

    /// An empty range.
    Empty,
}

/// Compact set of unique integers with adaptive storage.
pub struct IntSet {
    /// Active storage encoding.
    enc: Encoding,

    /// Storage for `i16`-encoded values.
    data16: Vec<i16>,

    /// Storage for `i32`-encoded values.
    data32: Vec<i32>,

    /// Storage for `i64`-encoded values.
    data64: Vec<i64>,
}

impl IntSet {
    /// Creates a new empty set using `i16` storage.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            enc: Encoding::Int16,
            data16: Vec::new(),
            data32: Vec::new(),
            data64: Vec::new(),
        }
    }

    /// Returns the number of elements in the set.
    #[must_use]
    #[inline]
    pub const fn len(&self) -> usize {
        match self.enc {
            Encoding::Int16 => self.data16.len(),
            Encoding::Int32 => self.data32.len(),
            Encoding::Int64 => self.data64.len(),
        }
    }

    /// Checks whether the set is empty.
    #[must_use]
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Checks whether the value is present in the set.
    #[must_use]
    #[inline]
    pub fn contains(
        &self,
        v: i64,
    ) -> bool {
        match self.enc {
            Encoding::Int16 => {
                if let Ok(x) = i16::try_from(v) {
                    self.data16.binary_search(&x).is_ok()
                } else {
                    false
                }
            }
            Encoding::Int32 => {
                if let Ok(x) = i32::try_from(v) {
                    self.data32.binary_search(&x).is_ok()
                } else {
                    false
                }
            }
            Encoding::Int64 => self.data64.binary_search(&v).is_ok(),
        }
    }

    /// Inserts a value into the set.
    ///
    /// Returns `true` if the value was newly inserted, or `false` if it was
    /// already present.
    pub fn insert(
        &mut self,
        v: i64,
    ) -> bool {
        let need = if (i64::from(i16::MIN)..=i64::from(i16::MAX)).contains(&v) {
            Encoding::Int16
        } else if (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&v) {
            Encoding::Int32
        } else {
            Encoding::Int64
        };

        if (need as u8) > (self.enc as u8) {
            self.upgrade(need);
        }

        match self.enc {
            Encoding::Int16 => {
                let x = v as i16;

                match self.data16.binary_search(&x) {
                    Ok(_) => false,
                    Err(pos) => {
                        self.data16.insert(pos, x);
                        true
                    }
                }
            }
            Encoding::Int32 => {
                let x = v as i32;

                match self.data32.binary_search(&x) {
                    Ok(_) => false,
                    Err(pos) => {
                        self.data32.insert(pos, x);
                        true
                    }
                }
            }
            Encoding::Int64 => match self.data64.binary_search(&v) {
                Ok(_) => false,
                Err(pos) => {
                    self.data64.insert(pos, v);
                    true
                }
            },
        }
    }

    /// Removes the given value from the set.
    ///
    /// Returns `true` if the value was present and removed.
    pub fn remove(
        &mut self,
        v: i64,
    ) -> bool {
        match self.enc {
            Encoding::Int16 => {
                if let Ok(x) = i16::try_from(v) {
                    if let Ok(pos) = self.data16.binary_search(&x) {
                        self.data16.remove(pos);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            Encoding::Int32 => {
                if let Ok(x) = i32::try_from(v) {
                    if let Ok(pos) = self.data32.binary_search(&x) {
                        self.data32.remove(pos);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                }
            }
            Encoding::Int64 => {
                if let Ok(pos) = self.data64.binary_search(&v) {
                    self.data64.remove(pos);
                    true
                } else {
                    false
                }
            }
        }
    }

    /// Creates an iterator over all elements in ascending order.
    #[must_use]
    #[inline]
    pub fn iter(&self) -> IntSetIter<'_> {
        match self.enc {
            Encoding::Int16 => IntSetIter::Int16(self.data16.iter()),
            Encoding::Int32 => IntSetIter::Int32(self.data32.iter()),
            Encoding::Int64 => IntSetIter::Int64(self.data64.iter()),
        }
    }

    /// Creates an iterator over all elements in descending order.
    #[must_use = "iterators are lazy and do nothing unless consumed"]
    #[inline]
    pub fn rev_iter(&self) -> impl DoubleEndedIterator<Item = i64> + ExactSizeIterator + '_ {
        self.iter().rev()
    }

    /// Creates an iterator over the inclusive `[start, end]` value range.
    #[must_use]
    pub fn iter_range(
        &self,
        start: i64,
        end: i64,
    ) -> IntSetRangeIter<'_> {
        if start > end {
            return IntSetRangeIter::empty();
        }

        match self.enc {
            Encoding::Int16 => {
                let start_idx = self.find_range_start_i16(start);
                let end_idx = self.find_range_end_i16(end);

                if start_idx >= end_idx {
                    IntSetRangeIter::empty()
                } else {
                    IntSetRangeIter::Int16(self.data16[start_idx..end_idx].iter())
                }
            }
            Encoding::Int32 => {
                let start_idx = self.find_range_start_i32(start);
                let end_idx = self.find_range_end_i32(end);

                if start_idx >= end_idx {
                    IntSetRangeIter::empty()
                } else {
                    IntSetRangeIter::Int32(self.data32[start_idx..end_idx].iter())
                }
            }
            Encoding::Int64 => {
                let start_idx = self.find_range_start_i64(start);
                let end_idx = self.find_range_end_i64(end);

                if start_idx >= end_idx {
                    IntSetRangeIter::empty()
                } else {
                    IntSetRangeIter::Int64(self.data64[start_idx..end_idx].iter())
                }
            }
        }
    }

    /// Finds the inclusive start index for `start` in the `i16` storage.
    #[inline]
    fn find_range_start_i16(
        &self,
        start: i64,
    ) -> usize {
        if start < i64::from(i16::MIN) {
            return 0;
        }

        if start > i64::from(i16::MAX) {
            return self.data16.len();
        }

        let start_val = i16::try_from(start).expect("start must fit in i16");

        self.data16
            .binary_search(&start_val)
            .unwrap_or_else(std::convert::identity)
    }

    /// Finds the exclusive end index for `end` in the `i16` storage.
    #[inline]
    fn find_range_end_i16(
        &self,
        end: i64,
    ) -> usize {
        if end < i64::from(i16::MIN) {
            return 0;
        }

        if end > i64::from(i16::MAX) {
            return self.data16.len();
        }

        let end_val = i16::try_from(end).expect("end must fit in i16");

        match self.data16.binary_search(&end_val) {
            Ok(idx) => idx + 1, // Include the matching element.
            Err(idx) => idx,
        }
    }

    /// Finds the inclusive start index for `start` in the `i32` storage.
    #[inline]
    fn find_range_start_i32(
        &self,
        start: i64,
    ) -> usize {
        if start < i64::from(i32::MIN) {
            return 0;
        }

        if start > i64::from(i32::MAX) {
            return self.data32.len();
        }

        let start_val = i32::try_from(start).expect("start must fit in i32");

        match self.data32.binary_search(&start_val) {
            Ok(idx) | Err(idx) => idx,
        }
    }

    /// Finds the exclusive end index for `end` in the `i32` storage.
    #[inline]
    fn find_range_end_i32(
        &self,
        end: i64,
    ) -> usize {
        if end < i64::from(i32::MIN) {
            return 0;
        }

        if end > i64::from(i32::MAX) {
            return self.data32.len();
        }

        let end_val = i32::try_from(end).expect("end must fit in i32");

        match self.data32.binary_search(&end_val) {
            Ok(idx) => idx + 1,
            Err(idx) => idx,
        }
    }

    /// Finds the inclusive start index for `start` in the `i64` storage.
    #[inline]
    fn find_range_start_i64(
        &self,
        start: i64,
    ) -> usize {
        match self.data64.binary_search(&start) {
            Ok(idx) | Err(idx) => idx,
        }
    }

    /// Finds the exclusive end index for `end` in the `i64` storage.
    #[inline]
    fn find_range_end_i64(
        &self,
        end: i64,
    ) -> usize {
        match self.data64.binary_search(&end) {
            Ok(idx) => idx + 1,
            Err(idx) => idx,
        }
    }

    /// Upgrades the internal encoding to support a wider value range.
    fn upgrade(
        &mut self,
        new_enc: Encoding,
    ) {
        match (self.enc, new_enc) {
            (Encoding::Int16, Encoding::Int32) => {
                self.data32 = self.data16.iter().copied().map(i32::from).collect();
                self.data16.clear();
            }
            (Encoding::Int16, Encoding::Int64) => {
                self.data64 = self.data16.iter().copied().map(i64::from).collect();
                self.data16.clear();
            }
            (Encoding::Int32, Encoding::Int64) => {
                self.data64 = self.data32.iter().copied().map(i64::from).collect();
                self.data32.clear();
            }
            _ => {}
        }

        self.enc = new_enc;
    }
}

impl Iterator for IntSetIter<'_> {
    type Item = i64;

    /// Advances the iterator and returns the next value in ascending order.
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            IntSetIter::Int16(iter) => iter.next().map(|&x| i64::from(x)),
            IntSetIter::Int32(iter) => iter.next().map(|&x| i64::from(x)),
            IntSetIter::Int64(iter) => iter.next().copied(),
        }
    }

    /// Returns the bounds on the remaining iterator length.
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            IntSetIter::Int16(iter) => iter.size_hint(),
            IntSetIter::Int32(iter) => iter.size_hint(),
            IntSetIter::Int64(iter) => iter.size_hint(),
        }
    }
}

impl ExactSizeIterator for IntSetIter<'_> {
    /// Returns the exact number of remaining elements.
    #[inline]
    fn len(&self) -> usize {
        match self {
            IntSetIter::Int16(iter) => iter.len(),
            IntSetIter::Int32(iter) => iter.len(),
            IntSetIter::Int64(iter) => iter.len(),
        }
    }
}

impl DoubleEndedIterator for IntSetIter<'_> {
    /// Advances the iterator from the back and returns the previous value.
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            IntSetIter::Int16(iter) => iter.next_back().map(|&x| i64::from(x)),
            IntSetIter::Int32(iter) => iter.next_back().map(|&x| i64::from(x)),
            IntSetIter::Int64(iter) => iter.next_back().copied(),
        }
    }
}

impl IntSetRangeIter<'_> {
    /// Creates an empty range iterator.
    #[inline]
    const fn empty() -> Self {
        IntSetRangeIter::Empty
    }
}

impl Iterator for IntSetRangeIter<'_> {
    type Item = i64;

    /// Advances the iterator and returns the next value in ascending order.
    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            IntSetRangeIter::Int16(iter) => iter.next().map(|&x| i64::from(x)),
            IntSetRangeIter::Int32(iter) => iter.next().map(|&x| i64::from(x)),
            IntSetRangeIter::Int64(iter) => iter.next().copied(),
            IntSetRangeIter::Empty => None,
        }
    }

    /// Returns the bounds on the remaining iterator length.
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            IntSetRangeIter::Int16(iter) => iter.size_hint(),
            IntSetRangeIter::Int32(iter) => iter.size_hint(),
            IntSetRangeIter::Int64(iter) => iter.size_hint(),
            IntSetRangeIter::Empty => (0, Some(0)),
        }
    }
}

impl ExactSizeIterator for IntSetRangeIter<'_> {
    /// Returns the exact number of remaining elements.
    #[inline]
    fn len(&self) -> usize {
        match self {
            IntSetRangeIter::Int16(iter) => iter.len(),
            IntSetRangeIter::Int32(iter) => iter.len(),
            IntSetRangeIter::Int64(iter) => iter.len(),
            IntSetRangeIter::Empty => 0,
        }
    }
}

impl DoubleEndedIterator for IntSetRangeIter<'_> {
    /// Advances the iterator from the back and returns the previous value.
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            IntSetRangeIter::Int16(iter) => iter.next_back().map(|&x| i64::from(x)),
            IntSetRangeIter::Int32(iter) => iter.next_back().map(|&x| i64::from(x)),
            IntSetRangeIter::Int64(iter) => iter.next_back().copied(),
            IntSetRangeIter::Empty => None,
        }
    }
}

impl<'a> IntoIterator for &'a IntSet {
    type Item = <IntSetIter<'a> as Iterator>::Item;
    type IntoIter = IntSetIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl Default for IntSet {
    /// Creates an empty set by default.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_insert_and_contains_i16() {
        let mut set = IntSet::new();

        assert!(set.insert(123));
        assert!(set.contains(123));
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn test_insert_and_contains_i32() {
        let mut set = IntSet::new();
        let val = i64::from(i16::MAX) + 1;

        assert!(set.insert(val));
        assert!(set.contains(val));
        assert_eq!(set.len(), 1);
        assert_eq!(set.enc, Encoding::Int32);
    }

    #[test]
    fn test_insert_and_contains_i64() {
        let mut set = IntSet::new();
        let val = i64::from(i32::MAX) + 1;

        assert!(set.insert(val));
        assert!(set.contains(val));
        assert_eq!(set.len(), 1);
        assert_eq!(set.enc, Encoding::Int64);
    }

    #[test]
    fn test_encoding_upgrade_chain() {
        let mut set = IntSet::new();

        assert!(set.insert(i64::from(i16::MAX)));
        assert_eq!(set.enc, Encoding::Int16);
        assert!(set.insert(i64::from(i16::MAX) + 1));
        assert_eq!(set.enc, Encoding::Int32);
        assert!(set.insert(i64::from(i32::MAX) + 1));
        assert_eq!(set.enc, Encoding::Int64);
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn test_remove() {
        let mut set = IntSet::new();

        set.insert(100);
        set.insert(200);

        assert!(set.remove(100));
        assert!(!set.contains(100));
        assert_eq!(set.len(), 1);
        assert!(!set.remove(999));
    }

    #[test]
    fn test_insert_duplicates() {
        let mut set = IntSet::new();

        assert!(set.insert(50));
        assert!(!set.insert(50));
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn test_iter_zero_copy() {
        let mut set = IntSet::new();

        set.insert(3);
        set.insert(1);
        set.insert(2);

        let items: Vec<_> = set.iter().collect();

        assert_eq!(items, vec![1, 2, 3]);
    }

    #[test]
    fn test_iter_exact_size() {
        let mut set = IntSet::new();

        for i in 0..10 {
            set.insert(i);
        }

        let mut iter = set.iter();

        assert_eq!(iter.len(), 10);

        iter.next();

        assert_eq!(iter.len(), 9);
    }

    #[test]
    fn test_rev_iter() {
        let mut set = IntSet::new();

        set.insert(1);
        set.insert(2);
        set.insert(3);

        let items: Vec<_> = set.rev_iter().collect();

        assert_eq!(items, vec![3, 2, 1]);
    }

    #[test]
    fn test_iter_range() {
        let mut set = IntSet::new();

        for i in 0..10 {
            set.insert(i);
        }

        let items: Vec<_> = set.iter_range(3, 6).collect();

        assert_eq!(items, vec![3, 4, 5, 6]);
    }

    #[test]
    fn test_iter_range_boundaries() {
        let mut set = IntSet::new();

        for i in 5..15 {
            set.insert(i);
        }

        // Start before range
        let items: Vec<_> = set.iter_range(0, 7).collect();

        assert_eq!(items, vec![5, 6, 7]);

        // End after range
        let items: Vec<_> = set.iter_range(12, 20).collect();

        assert_eq!(items, vec![12, 13, 14]);

        // Completely outside
        let items: Vec<_> = set.iter_range(0, 3).collect();

        assert_eq!(items, Vec::<i64>::new());

        let items: Vec<_> = set.iter_range(20, 30).collect();

        assert_eq!(items, Vec::<i64>::new());
    }

    #[test]
    fn test_iter_range_inverted() {
        let mut set = IntSet::new();

        for i in 0..10 {
            set.insert(i);
        }

        let items: Vec<_> = set.iter_range(6, 3).collect();

        assert_eq!(items, Vec::<i64>::new());
    }

    #[test]
    fn test_iter_range_i32() {
        let mut set = IntSet::new();
        let base = i64::from(i16::MAX) + 1000;

        for i in 0..10 {
            set.insert(base + i);
        }

        let items: Vec<_> = set.iter_range(base + 3, base + 6).collect();

        assert_eq!(items, vec![base + 3, base + 4, base + 5, base + 6]);
    }

    #[test]
    fn test_iter_range_rev() {
        let mut set = IntSet::new();

        for i in 0..10 {
            set.insert(i);
        }

        let items: Vec<_> = set.iter_range(3, 6).rev().collect();

        assert_eq!(items, vec![6, 5, 4, 3]);
    }

    #[test]
    fn test_iter_empty() {
        let set = IntSet::new();

        assert_eq!(set.iter().count(), 0);
        assert_eq!(set.rev_iter().count(), 0);
        assert_eq!(set.iter_range(0, 10).count(), 0);
    }

    #[test]
    fn test_insert_max_min_edges() {
        let mut set = IntSet::new();
        let values = [
            i64::from(i16::MIN),
            i64::from(i16::MAX),
            i64::from(i32::MIN),
            i64::from(i32::MAX),
            i64::MIN,
            i64::MAX,
        ];

        for &v in &values {
            assert!(set.insert(v), "insert({v}) should succeed");
            assert!(set.contains(v), "contains({v}) should return true");
        }

        assert_eq!(set.len(), values.len());
    }

    #[test]
    fn test_iter_no_allocations() {
        let mut set = IntSet::new();

        for i in 0..1000 {
            set.insert(i);
        }

        // Просто проверяем, что итератор работает без паники
        let count = set.iter().count();

        assert_eq!(count, 1000);

        // И обратный тоже
        let count = set.rev_iter().count();

        assert_eq!(count, 1000);
    }

    #[test]
    fn test_iter_ordered() {
        let mut set = IntSet::new();

        set.insert(3);
        set.insert(1);
        set.insert(2);

        let items: Vec<_> = set.iter().collect();

        assert_eq!(items, vec![1, 2, 3]);
    }

    #[test]
    fn test_iter_large() {
        let mut set = IntSet::new();

        for i in 1000..1010 {
            set.insert(i64::from(i));
        }

        let collected: Vec<_> = set.iter().collect();

        assert_eq!(collected, (1000..1010).map(i64::from).collect::<Vec<_>>());
    }
}
