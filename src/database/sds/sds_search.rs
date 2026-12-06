//! Byte-oriented search and splitting for [`Sds`].
//!
//! All operations work on raw bytes and do not require valid UTF-8. `find` and
//! `rfind` return byte offsets, and an empty needle matches at offset `0` and
//! `len` respectively. `split` and `splitn` never treat an empty separator as
//! a match.
//!
//! Inherent methods shadow their `[u8]` counterparts exposed through `Deref`;
//! use [`Sds::as_slice`] to reach the slice versions. Substring search runs in
//! O(n) on typical input and O(n·m) in the worst case.

use std::iter::FusedIterator;

use crate::Sds;

/// Number of parts `splitn` reserves up front; `n` is user-controlled and may
/// be arbitrarily large.
const SPLITN_PREAALLOC: usize = 8;

/// An iterator over subsections of a string separated by a byte pattern.
///
/// Created by [`Sds::split`]. The iterator borrows both the string (`'a`) and
/// the separator (`'b`) and yields slices without copying.
#[derive(Debug, Clone)]
pub struct SdsSplit<'a, 'b> {
    rest: Option<&'a [u8]>,
    sep: &'b [u8],
}

impl<'a> Iterator for SdsSplit<'a, '_> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        let rest = self.rest?;

        if let Some(pos) = find_sep(rest, self.sep) {
            self.rest = Some(&rest[pos + self.sep.len()..]);

            Some(&rest[..pos])
        } else {
            self.rest = None;

            Some(rest)
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self.rest {
            None => (0, Some(0)),
            Some(rest) => {
                // Непересикающихся разделителей не больше len/sep_len
                let max = if self.sep.is_empty() {
                    1
                } else {
                    rest.len() / self.sep.len() + 1
                };

                (1, Some(max))
            }
        }
    }
}

impl Sds {
    /// Returns `true` if the string starts with `prefix`.
    ///
    /// An empty prefix matches every string.
    #[must_use]
    pub fn starts_with(
        &self,
        prefix: &[u8],
    ) -> bool {
        self.as_slice().starts_with(prefix)
    }

    /// Returns `true` if the string ends with `suffix`.
    ///
    /// An empty suffix matches every string.
    #[must_use]
    pub fn ends_with(
        &self,
        suffix: &[u8],
    ) -> bool {
        self.as_slice().ends_with(suffix)
    }

    /// Returns `true` if the string contains `needle`.
    ///
    /// An empty needle matches every string. This shadows
    /// `<[u8]>::contains(&u8)`; use `needle = &[byte]` or [`Sds::as_slice`] to
    /// search for a single byte.
    #[must_use]
    pub fn contains(
        &self,
        needle: &[u8],
    ) -> bool {
        find_bytes(self.as_slice(), needle).is_some()
    }

    /// Returns the byte offset of the first occurrence of `needle`.
    ///
    /// An empty needle returns `Some(0)`.
    #[must_use]
    pub fn find(
        &self,
        needle: &[u8],
    ) -> Option<usize> {
        find_bytes(self.as_slice(), needle)
    }

    /// Returns the byte offset of the last occurrence of `needle`.
    ///
    /// An empty needle returns `Some(len)`. The returned offset is the start
    /// of the match.
    #[must_use]
    pub fn rfind(
        &self,
        needle: &[u8],
    ) -> Option<usize> {
        rfind_bytes(self.as_slice(), needle)
    }

    /// Splits the string at `mid` into two owned values.
    ///
    /// The returned halves are new [`Sds`] values; they do not share storage
    /// with the original.
    ///
    /// # Panics
    ///
    /// Panics if `mid > self.len()`. Use [`Sds::split_at_checked`] for
    /// untrusted input.
    #[must_use]
    pub fn split_at(
        &self,
        mid: usize,
    ) -> (Sds, Sds) {
        match self.split_at_checked(mid) {
            Some(parts) => parts,
            None => panic!("Sds::split_at: mid ({mid}) > len ({})", self.len()),
        }
    }

    /// Splits the string at `mid`, returning `None` if `mid > self.len()`.
    ///
    /// The returned halves are new [`Sds`] values; they do not share storage
    /// with the original.
    #[must_use]
    pub fn split_at_checked(
        &self,
        mid: usize,
    ) -> Option<(Sds, Sds)> {
        if mid > self.len() {
            return None;
        }

        let (head, tail) = self.as_slice().split_at(mid);

        Some((Sds::from_bytes(head), Sds::from_bytes(tail)))
    }

    /// Returns an iterator over subsections separated by `sep`.
    ///
    /// Adjacent, leading, and trailing separators produce empty subsections;
    /// separators do not overlap. An empty `sep` yields the whole string, and
    /// an empty string yields one empty subsection. This shadows
    /// `<[u8]>::split(predicate)`.
    #[must_use]
    #[inline]
    pub fn split<'a, 'b>(
        &'a self,
        sep: &'b [u8],
    ) -> SdsSplit<'a, 'b> {
        SdsSplit {
            rest: Some(self.as_slice()),
            sep,
        }
    }

    /// Splits the string into at most `n` parts separated by `sep`.
    ///
    /// At most `n - 1` splits are performed, and the unsplit remainder becomes
    /// the last part. `n == 0` returns an empty vector; `n == 1` or an empty
    /// `sep` returns the whole string. Each part is a new [`Sds`] value.
    #[must_use]
    pub fn splitn(
        &self,
        n: usize,
        sep: &[u8],
    ) -> Vec<Sds> {
        if n == 0 {
            return Vec::new();
        }

        let mut parts = Vec::with_capacity(n.min(SPLITN_PREAALLOC));
        let mut rest = self.as_slice();

        // Не более `n - 1` разрезов, остаток всегда становится последней частью
        while parts.len() + 1 < n {
            match find_sep(rest, sep) {
                Some(pos) => {
                    parts.push(Sds::from_bytes(&rest[..pos]));
                    rest = &rest[pos + sep.len()..];
                }
                None => break,
            }
        }

        parts.push(Sds::from_bytes(rest));

        parts
    }
}

impl FusedIterator for SdsSplit<'_, '_> {}

/// Returns the byte offset of the first occurrence of `needle` in `haystack`.
///
/// An empty needle matches at offset `0`; a needle longer than the haystack
/// never matches. Matches may overlap.
#[must_use]
pub fn find_bytes(
    haystack: &[u8],
    needle: &[u8],
) -> Option<usize> {
    let m = needle.len();

    if m == 0 {
        return Some(0);
    }

    if m > haystack.len() {
        return None;
    }

    let first = needle[0];
    let last = needle[m - 1];
    // Последняя позиция, с которой щаблон ещё помещается целиком
    let last_start = haystack.len() - m;
    let mut from = 0;

    while from <= last_start {
        // Кандидат - ближайший байт, равный первому байту шаблона
        let start = from
            + haystack[from..=last_start]
                .iter()
                .position(|&b| b == first)?;

        // Дешёвый фильтр по последнему байту, затем полное сравнение
        if haystack[start + m - 1] == last && haystack[start..start + m] == *needle {
            return Some(start);
        }

        from = start + 1;
    }

    None
}

/// Returns the byte offset of the last occurrence of `needle` in `haystack`.
///
/// An empty needle matches at `haystack.len()`; a needle longer than the
/// haystack never matches. The returned offset is the start of the match.
fn rfind_bytes(
    haystack: &[u8],
    needle: &[u8],
) -> Option<usize> {
    let m = needle.len();

    if m == 0 {
        return Some(haystack.len());
    }

    if m > haystack.len() {
        return None;
    }

    let first = needle[0];
    let last = needle[m - 1];
    // Допустимые позиции начала - `0..to` (`to` не влючается)
    let mut to = haystack.len() - m + 1;

    while to > 0 {
        let start = haystack[..to].iter().rposition(|&b| b == first)?;

        if haystack[start + m - 1] == last && haystack[start..start + m] == *needle {
            return Some(start);
        }

        to = start;
    }

    None
}

/// Returns the first occurrence of `sep`, treating an empty separator as no
/// match.
#[inline]
fn find_sep(
    haystack: &[u8],
    sep: &[u8],
) -> Option<usize> {
    if sep.is_empty() {
        None
    } else {
        find_bytes(haystack, sep)
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn sds(s: &str) -> Sds {
        Sds::from_str(s)
    }

    /// Returns a string of `n` copies of `byte`, stored on the heap when
    /// `n > INLINE_CAP`.
    fn filled(
        byte: u8,
        n: usize,
    ) -> Sds {
        Sds::from_bytes(vec![byte; n])
    }

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).expect("the test uses only ASCII")
    }

    fn all_strings(
        alphabet: &[u8],
        max_len: usize,
    ) -> Vec<Vec<u8>> {
        let mut all = vec![Vec::new()];
        let mut layer = vec![Vec::new()];

        for _ in 0..max_len {
            let mut next = Vec::with_capacity(layer.len() * alphabet.len());

            for prefix in &layer {
                for &c in alphabet {
                    let mut s = prefix.clone();

                    s.push(c);
                    next.push(s);
                }
            }

            all.extend(next.iter().cloned());

            layer = next;
        }

        all
    }

    /// Deterministic xorshift64* generator, avoiding a dependency on `rand`.
    struct XorShift(u64);

    impl XorShift {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(
            &mut self,
            n: usize,
        ) -> usize {
            (self.next_u64() % n as u64) as usize
        }
    }

    /// Returns `split` segments as `Vec<Vec<u8>>` for convenient comparison.
    fn split_vec(
        s: &Sds,
        sep: &[u8],
    ) -> Vec<Vec<u8>> {
        s.split(sep).map(<[u8]>::to_vec).collect()
    }

    fn splitn_vec(
        s: &Sds,
        n: usize,
        sep: &[u8],
    ) -> Vec<Vec<u8>> {
        s.splitn(n, sep)
            .iter()
            .map(|p| p.as_slice().to_vec())
            .collect()
    }

    fn owned(items: &[&str]) -> Vec<Vec<u8>> {
        items.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn test_starts_with_ends_with_enpty_pattern_is_true() {
        for s in [
            Sds::default(),
            sds("abc"),
            filled(b'x', Sds::INLINE_CAP + 5),
        ] {
            assert!(s.starts_with(b""));
            assert!(s.ends_with(b""));
        }
    }

    #[test]
    fn test_starts_with_basic() {
        let s = sds("hello world");

        assert!(s.starts_with(b"hello"));
        assert!(s.starts_with(b"h"));
        assert!(!s.starts_with(b"world"));
        assert!(!s.starts_with(b"Hello"));
    }

    #[test]
    fn test_ends_with_basic() {
        let s = sds("hello world");

        assert!(s.ends_with(b"world"));
        assert!(s.ends_with(b"d"));
        assert!(!s.ends_with(b"hello"));
        assert!(!s.ends_with(b"World"));
    }

    #[test]
    fn test_starts_with_ends_with_whole_string() {
        let s = sds("abc");

        assert!(s.starts_with(b"abc"));
        assert!(s.ends_with(b"abc"));
    }

    #[test]
    fn test_starts_with_ends_with_pattern_longer_than_string() {
        let s = sds("abc");

        assert!(!s.starts_with(b"abcd"));
        assert!(!s.ends_with(b"xabc"));
        assert!(!Sds::default().starts_with(b"a"));
        assert!(!Sds::default().ends_with(b"a"));
    }

    #[test]
    fn test_starts_with_ends_with_binary_bytes() {
        let s = Sds::from_bytes([0x00u8, 0xFF, 0x10, 0x00]);

        assert!(s.starts_with(&[0x00, 0xFF]));
        assert!(s.ends_with(&[0x10, 0x00]));
        assert!(!s.starts_with(&[0xFF]));
        assert!(!s.ends_with(&[0xFF]));
    }

    #[test]
    fn test_starts_with_ends_with_on_heap_string() {
        let mut data = b"PREFIX".to_vec();

        data.extend_from_slice(&[b'.'; 40]);
        data.extend_from_slice(b"SUFFIX");

        let s = Sds::from_bytes(&data);

        assert!(!s.is_inline());
        assert!(s.starts_with(b"PREFIX"));
        assert!(s.ends_with(b"SUFFIX"));
        assert!(!s.starts_with(b"SUFFIX"));
        assert!(!s.ends_with(b"PREFIX"));
    }

    #[test]
    fn test_find_in_empty_string() {
        let s = Sds::default();

        assert_eq!(s.find(b""), Some(0));
        assert_eq!(s.rfind(b""), Some(0));
        assert!(s.contains(b""));
        assert_eq!(s.find(b"a"), None);
        assert_eq!(s.rfind(b"a"), None);
        assert!(!s.contains(b"a"));
    }

    #[test]
    fn test_find_empty_needle_semantics_match_std() {
        let s = sds("abc");

        assert_eq!(s.find(b""), Some(0));
        assert_eq!(s.rfind(b""), Some(3));
        assert!(s.contains(b""));
    }

    #[test]
    fn test_find_needle_longer_than_haystack() {
        let s = sds("abc");
        let needles: [&[u8]; 3] = [b"abcd", b"xabc", b"abcabc"];

        for needle in needles {
            assert_eq!(s.find(needle), None);
            assert_eq!(s.rfind(needle), None);
            assert!(!s.contains(needle));
        }
    }

    #[test]
    fn test_find_needle_equal_to_haystack() {
        let s = sds("abc");

        assert_eq!(s.find(b"abc"), Some(0));
        assert_eq!(s.rfind(b"abc"), Some(0));
        assert!(s.contains(b"abc"));
    }

    #[test]
    fn test_find_at_start_middle_and_end() {
        let s = sds("abcdef");

        for (needle, pos) in [(&b"ab"[..], 0), (b"cd", 2), (b"ef", 4)] {
            assert_eq!(s.find(needle), Some(pos));
            assert_eq!(s.rfind(needle), Some(pos));
            assert!(s.contains(needle));
        }
    }

    #[test]
    fn test_find_returns_first_and_rfind_returns_last_occurrence() {
        let s = sds("abcabcabc");

        assert_eq!(s.find(b"abc"), Some(0));
        assert_eq!(s.rfind(b"abc"), Some(6));
        assert_eq!(s.find(b"ca"), Some(2));
        assert_eq!(s.rfind(b"ca"), Some(5));
    }

    #[test]
    fn test_find_handles_overlapping_occurrences() {
        let s = sds("aaaa");

        assert_eq!(s.find(b"aa"), Some(0));
        assert_eq!(s.rfind(b"aa"), Some(2));
        assert_eq!(s.find(b"aaaa"), Some(0));
        assert_eq!(s.find(b"aaaaa"), None);
    }

    #[test]
    fn test_find_survives_false_starts() {
        // Каждая позиция совпадает с первым байтом шаблона, но не целиком.
        let s = sds("aaaaaab");

        assert_eq!(s.find(b"aaab"), Some(3));
        assert_eq!(s.rfind(b"aaab"), Some(3));
        assert_eq!(sds("aaaaaaa").find(b"aaab"), None);
        assert_eq!(sds("aaaaaaa").rfind(b"aaab"), None);
        // Первый и последний байты совпадают, середина — нет.
        assert_eq!(sds("abxbabxb").find(b"abab"), None);
        assert_eq!(sds("abxbabxb").rfind(b"abab"), None);
    }

    #[test]
    fn test_find_single_byte_needle() {
        let s = sds("a-b-c");

        assert_eq!(s.find(b"-"), Some(1));
        assert_eq!(s.rfind(b"-"), Some(3));
        assert_eq!(s.find(b"z"), None);
        assert_eq!(s.rfind(b"z"), None);
    }

    #[test]
    fn test_find_binary_data_with_nul_bytes() {
        let s = Sds::from_bytes([0u8, 1, 0, 2, 0, 3]);

        assert_eq!(s.find(&[0, 2]), Some(2));
        assert_eq!(s.find(&[0]), Some(0));
        assert_eq!(s.rfind(&[0]), Some(4));
        assert!(!s.contains(&[3, 0]));
    }

    #[test]
    fn test_find_works_across_inline_heap_boundary() {
        let needle = b"NEEDLE";

        for pos in Sds::INLINE_CAP.saturating_sub(8)..Sds::INLINE_CAP + 8 {
            let mut data = vec![b'x'; pos];

            data.extend_from_slice(needle);
            data.extend_from_slice(b"yyy");

            let s = Sds::from_bytes(&data);

            assert_eq!(s.find(needle), Some(pos), "find, pos = {pos}");
            assert_eq!(s.rfind(needle), Some(pos), "rfind, pos = {pos}");
            assert!(s.contains(needle));
        }
    }

    #[test]
    fn test_find_in_long_heap_string_at_tail() {
        let mut data = vec![b'a'; 10_000];

        data.extend_from_slice(b"b");

        let s = Sds::from_bytes(&data);

        assert_eq!(s.find(b"ab"), Some(9_999));
        assert_eq!(s.rfind(b"ab"), Some(9_999));
        assert_eq!(s.find(b"ba"), None);
    }

    #[test]
    fn test_find_rfind_contains_match_std_exhaustive() {
        let haystacks = all_strings(b"ab", 9);
        let needles = all_strings(b"ab", 4);

        for h in &haystacks {
            let s = Sds::from_bytes(h);
            let hs = text(h);

            for n in &needles {
                let ns = text(n);

                assert_eq!(s.find(n), hs.find(ns), "find({ns:?}) in {hs:?}");
                assert_eq!(s.rfind(n), hs.rfind(ns), "rfind({ns:?}) in {hs:?}");
                assert_eq!(s.contains(n), hs.contains(ns), "contains({ns:?}) in {hs:?}");
            }
        }
    }

    #[test]
    fn test_find_rfind_match_std_on_random_inputs() {
        let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
        let alphabet = b"abc";

        for _ in 0..20_000 {
            let h_len = rng.below(90);
            let n_len = rng.below(8);
            let h: Vec<u8> = (0..h_len).map(|_| alphabet[rng.below(3)]).collect();
            let n: Vec<u8> = (0..n_len).map(|_| alphabet[rng.below(3)]).collect();
            let s = Sds::from_bytes(&h);
            let (hs, ns) = (text(&h), text(&n));

            assert_eq!(s.find(&n), hs.find(ns), "find({ns:?}) in {hs:?}");
            assert_eq!(s.rfind(&n), hs.rfind(ns), "rfind({ns:?}) in {hs:?}");
        }
    }

    #[test]
    fn test_split_at_middle() {
        let (head, tail) = sds("hello world").split_at(5);

        assert_eq!(head.as_slice(), b"hello");
        assert_eq!(tail.as_slice(), b" world");
        head.debug_assert_invariants();
        tail.debug_assert_invariants();
    }

    #[test]
    fn test_split_at_zero_and_len() {
        let s = sds("abc");

        let (head, tail) = s.split_at(0);
        assert!(head.is_empty());
        assert_eq!(tail.as_slice(), b"abc");

        let (head, tail) = s.split_at(3);
        assert_eq!(head.as_slice(), b"abc");
        assert!(tail.is_empty());
    }

    #[test]
    fn test_split_at_empty_string() {
        let (head, tail) = Sds::default().split_at(0);

        assert!(head.is_empty());
        assert!(tail.is_empty());
        assert!(head.is_inline() && tail.is_inline());
    }

    #[test]
    fn test_split_at_every_index_roundtrips_concatenation() {
        for len in [0, 1, 5, Sds::INLINE_CAP, Sds::INLINE_CAP + 1, 60] {
            let data: Vec<u8> = (0..len).map(|i| i as u8).collect();
            let s = Sds::from_bytes(&data);

            for mid in 0..=len {
                let (head, tail) = s.split_at(mid);

                assert_eq!(head.len(), mid);
                assert_eq!(tail.len(), len - mid);

                let mut joined = head.as_slice().to_vec();

                joined.extend_from_slice(tail.as_slice());

                assert_eq!(joined, data, "len = {len}, mid = {mid}");

                head.debug_assert_invariants();
                tail.debug_assert_invariants();
            }
        }
    }

    #[test]
    fn test_split_at_heap_string_yields_inline_parts_when_short() {
        let s = filled(b'x', Sds::INLINE_CAP + 10);

        assert!(!s.is_inline());

        let (head, tail) = s.split_at(4);

        assert!(head.is_inline());
        assert!(!tail.is_inline());
        assert_eq!(tail.len(), Sds::INLINE_CAP + 6);
    }

    #[test]
    #[should_panic(expected = "Sds::split_at")]
    fn test_split_at_out_of_range_panics() {
        let _ = sds("abc").split_at(4);
    }

    #[test]
    fn test_split_at_checked_boundaries() {
        let s = sds("abc");

        assert!(s.split_at_checked(0).is_some());
        assert!(s.split_at_checked(3).is_some());
        assert!(s.split_at_checked(4).is_none());
        assert!(s.split_at_checked(usize::MAX).is_none());
        assert!(Sds::default().split_at_checked(1).is_none());
    }

    #[test]
    fn test_split_without_separator_returns_whole_string() {
        assert_eq!(split_vec(&sds("abc"), b","), owned(&["abc"]));
    }

    #[test]
    fn test_split_basic() {
        assert_eq!(split_vec(&sds("a,b,c"), b","), owned(&["a", "b", "c"]));
    }

    #[test]
    fn test_split_leading_trailing_and_consecutive_separators() {
        assert_eq!(
            split_vec(&sds(",a,,b,"), b","),
            owned(&["", "a", "", "b", ""])
        );
    }

    #[test]
    fn test_split_empty_string_yields_one_empty_segment() {
        assert_eq!(split_vec(&Sds::default(), b","), owned(&[""]));
    }

    #[test]
    fn test_split_only_separators() {
        assert_eq!(split_vec(&sds(",,,"), b","), owned(&["", "", "", ""]));
    }

    #[test]
    fn test_split_multibyte_separator() {
        assert_eq!(split_vec(&sds("a::b::c"), b"::"), owned(&["a", "b", "c"]));
        assert_eq!(split_vec(&sds("a:::b"), b"::"), owned(&["a", ":b"]));
    }

    #[test]
    fn test_split_separators_do_not_overlap() {
        assert_eq!(split_vec(&sds("aaa"), b"aa"), owned(&["", "a"]));
        assert_eq!(split_vec(&sds("aaaa"), b"aa"), owned(&["", "", ""]));
    }

    #[test]
    fn test_split_separator_longer_than_string() {
        assert_eq!(split_vec(&sds("ab"), b"abc"), owned(&["ab"]));
    }

    #[test]
    fn test_split_separator_equals_string() {
        assert_eq!(split_vec(&sds("abc"), b"abc"), owned(&["", ""]));
    }

    #[test]
    fn split_empty_separator_returns_whole_string() {
        assert_eq!(split_vec(&sds("abc"), b""), owned(&["abc"]));
        assert_eq!(split_vec(&Sds::default(), b""), owned(&[""]));
    }

    #[test]
    fn test_split_empty_separator_terminates() {
        // Регрессия: пустой разделитель не должен давать бесконечный цикл.
        let s = sds("abc");

        assert_eq!(s.split(b"").take(100).count(), 1);
    }

    #[test]
    fn test_split_is_fused() {
        let s = sds("a,b");
        let mut it = s.split(b",");

        assert!(it.next().is_some());
        assert!(it.next().is_some());
        assert!(it.next().is_none());
        assert!(it.next().is_none());
        assert!(it.next().is_none());
    }

    #[test]
    fn test_split_is_lazy_and_clonable() {
        let s = sds("a,b,c");
        let mut it = s.split(b",");

        assert_eq!(it.next(), Some(&b"a"[..]));

        let snapshot = it.clone();

        assert_eq!(it.count(), 2);
        assert_eq!(snapshot.count(), 2);
    }

    #[test]
    fn test_split_segments_borrow_from_source() {
        let s = sds("ab,cd");
        let base = s.as_slice().as_ptr() as usize;
        let end = base + s.len();

        for part in s.split(b",") {
            let p = part.as_ptr() as usize;

            assert!(p >= base && p + part.len() <= end, "сегмент вне строки");
        }
    }

    #[test]
    fn test_split_size_hint_is_consistent() {
        let seps: [&[u8]; 4] = [b"a", b"ab", b"bb", b""];

        for h in all_strings(b"ab", 6) {
            let s = Sds::from_bytes(&h);

            for sep in seps {
                let it = s.split(sep);
                let (lo, hi) = it.size_hint();
                let count = it.count();

                assert!(lo <= count, "lo = {lo}, count = {count}");

                if let Some(hi) = hi {
                    assert!(count <= hi, "hi = {hi}, count = {count}");
                }
            }
        }
    }

    #[test]
    fn test_split_matches_std_exhaustive() {
        let haystacks = all_strings(b"ab", 8);
        let seps: Vec<Vec<u8>> = all_strings(b"ab", 3)
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();

        for h in &haystacks {
            let s = Sds::from_bytes(h);
            let hs = text(h);

            for sep in &seps {
                let expected: Vec<Vec<u8>> =
                    hs.split(text(sep)).map(|p| p.as_bytes().to_vec()).collect();

                assert_eq!(
                    split_vec(&s, sep),
                    expected,
                    "split({:?}) of {hs:?}",
                    text(sep)
                );
            }
        }
    }

    #[test]
    fn test_split_long_heap_string() {
        let mut data = Vec::new();

        for i in 0..50 {
            data.extend_from_slice(format!("item{i};").as_bytes());
        }
        let s = Sds::from_bytes(&data);

        assert!(!s.is_inline());

        let parts = split_vec(&s, b";");

        assert_eq!(parts.len(), 51);
        assert_eq!(parts[0], b"item0");
        assert_eq!(parts[49], b"item49");
        assert_eq!(parts[50], b"");
    }

    #[test]
    fn test_splitn_zero_yields_nothing() {
        assert_eq!(sds("a,b").splitn(0, b","), [] as [Sds; 0]);
    }

    #[test]
    fn test_splitn_one_returns_whole_string() {
        assert_eq!(splitn_vec(&sds("a,b,c"), 1, b","), owned(&["a,b,c"]));
    }

    #[test]
    fn test_splitn_keeps_remainder_in_last_part() {
        let s = sds("a,b,c,d");

        assert_eq!(splitn_vec(&s, 2, b","), owned(&["a", "b,c,d"]));
        assert_eq!(splitn_vec(&s, 3, b","), owned(&["a", "b", "c,d"]));
    }

    #[test]
    fn test_splitn_exact_and_more_than_available() {
        let s = sds("a,b,c,d");

        assert_eq!(splitn_vec(&s, 4, b","), owned(&["a", "b", "c", "d"]));
        assert_eq!(splitn_vec(&s, 10, b","), owned(&["a", "b", "c", "d"]));
    }

    #[test]
    fn test_splitn_empty_separator_returns_whole_string() {
        assert_eq!(splitn_vec(&sds("abc"), 3, b""), owned(&["abc"]));
    }

    #[test]
    fn test_splitn_empty_input_yields_one_empty_part() {
        assert_eq!(splitn_vec(&Sds::default(), 3, b","), owned(&[""]));
    }

    #[test]
    fn test_splitn_huge_n_does_not_overallocate() {
        // Регрессия: `Vec::with_capacity(usize::MAX)` паниковал бы.
        let parts = splitn_vec(&sds("a,b"), usize::MAX, b",");

        assert_eq!(parts, owned(&["a", "b"]));
    }

    #[test]
    fn test_splitn_parts_pick_inline_or_heap_by_length() {
        let long = "x".repeat(Sds::INLINE_CAP + 5);
        let s = sds(&format!("ab,{long}"));
        let parts = s.splitn(2, b",");

        assert!(parts[0].is_inline());
        assert!(!parts[1].is_inline());

        for p in &parts {
            p.debug_assert_invariants();
        }
    }

    #[test]
    fn test_splitn_matches_std_exhaustive() {
        let haystacks = all_strings(b"ab", 8);
        let seps: Vec<Vec<u8>> = all_strings(b"ab", 3)
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();

        for h in &haystacks {
            let s = Sds::from_bytes(h);
            let hs = text(h);

            for sep in &seps {
                for n in 0..=5 {
                    let expected: Vec<Vec<u8>> = hs
                        .splitn(n, text(sep))
                        .map(|p| p.as_bytes().to_vec())
                        .collect();

                    assert_eq!(
                        splitn_vec(&s, n, sep),
                        expected,
                        "splitn({n}, {:?}) of {hs:?}",
                        text(sep)
                    );
                }
            }
        }
    }

    #[test]
    fn test_slice_versions_remain_reachable_via_as_slice() {
        let s = sds("abc");

        // inherent-версия ищет подстроку...
        assert!(s.contains(b"bc"));
        // ...а срезовая — один байт.
        assert!(s.as_slice().contains(&b'b'));
        assert!(!s.as_slice().contains(&b'z'));
    }
}
