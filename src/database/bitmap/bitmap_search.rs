//! Bit position search (BITPOS) for dense and compressed bitmap.
//!
//! Search cost is position-dependent: `first_*` returns on the first match,
//! `last_*` scans backward from `end` and pays for the distance to the last
//! match. Dense scans skip equal bytes in 32-byte (AVX2) or 8-byte chunks.

use crate::database::bitmap_compressed::{
    AdaptiveBitmap, CompressedBitmap, Container, Repr, Words, CHUNK_BITS,
};

////////////////////////////////////////////////////////////////////////////////
// Dense search
////////////////////////////////////////////////////////////////////////////////

/// Finds the first set bit in `[start, end]`.
#[must_use]
pub fn find_first_set_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    find_bit(bytes, start, end, true)
}

/// Finds the first clear bit in `[start, end]`.
#[must_use]
pub fn find_first_clear_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    find_bit(bytes, start, end, false)
}

/// Finds the last set bit in `[start, end]`.
#[must_use]
pub fn find_last_set_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    rfind_bit(bytes, start, end, true)
}

/// Finds the last clear bit in `[start, end]`.
#[must_use]
pub fn find_last_clear_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    rfind_bit(bytes, start, end, false)
}

fn find_bit(
    bytes: &[u8],
    start: usize,
    end: usize,
    target: bool,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));

    if start >= end {
        return None;
    }

    let first = start / 8;
    let last = (end - 1) / 8;
    let x = probe(bytes, first, start, end, target);

    if x != 0 {
        return Some(first * 8 + x.leading_zeros() as usize);
    }

    if first == last {
        return None;
    }

    let fill = if target { 0x00 } else { 0xFF };
    let idx = find_byte_ne(bytes, first + 1, last + 1, fill)?;
    let x = probe(bytes, idx, start, end, target);

    (x != 0).then(|| idx * 8 + x.leading_zeros() as usize)
}

fn rfind_bit(
    bytes: &[u8],
    start: usize,
    end: usize,
    target: bool,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));

    if start >= end {
        return None;
    }

    let first = start / 8;
    let last = (end - 1) / 8;
    let x = probe(bytes, last, start, end, target);

    if x != 0 {
        return Some(last * 8 + 7 - x.trailing_zeros() as usize);
    }
    if first == last {
        return None;
    }

    let fill = if target { 0x00 } else { 0xFF };
    let idx = rfind_byte_ne(bytes, first, last, fill)?;
    let x = probe(bytes, idx, start, end, target);

    (x != 0).then(|| idx * 8 + 7 - x.trailing_zeros() as usize)
}

/// Byte `idx` with bits outside `[start, end]` cleared, normalized so that a
/// set bit always marks a match for `target`.
const fn probe(
    bytes: &[u8],
    idx: usize,
    start: usize,
    end: usize,
    target: bool,
) -> u8 {
    let first = start / 8;
    let last = (end - 1) / 8;
    let mut x = if target { bytes[idx] } else { !bytes[idx] };

    if idx == first {
        x &= 0xFFu8 >> (start % 8);
    }
    if idx == last {
        x &= 0xFFu8 << (8 - (end - last * 8));
    }

    x
}

fn load_u64_le(
    bytes: &[u8],
    at: usize,
) -> u64 {
    let mut chunk = [0u8; 8];

    chunk.copy_from_slice(&bytes[at..at + 8]);

    u64::from_le_bytes(chunk)
}

/// First index in `[from, to]` whose byte differs from `fill`.
fn find_byte_ne_scalar(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    let pattern = u64::from_le_bytes([fill; 8]);
    let mut i = from;

    while to - i >= 8 {
        let diff = load_u64_le(bytes, i) ^ pattern;

        if diff != 0 {
            return Some(i + (diff.trailing_zeros() / 8) as usize);
        }

        i += 8;
    }

    (i..to).find(|&j| bytes[j] != fill)
}

/// Dispatches to AVX2 for long spans and to 64-bit words otherwise.
fn find_byte_ne(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    debug_assert!(from <= to && to <= bytes.len());

    #[cfg(target_arch = "x86_64")]
    if to - from >= 64 && is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 was detected at runtime and `to <= bytes.len()`
        return unsafe { find_byte_ne_avx2(bytes, from, to, fill) };
    }

    find_byte_ne_scalar(bytes, from, to, fill)
}

/// Last index in `[from, to]` whose byte differs from `fill`.
fn rfind_byte_ne_scalar(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    let pattern = u64::from_le_bytes([fill; 8]);
    let mut end = to;

    while end - from >= 8 {
        let diff = load_u64_le(bytes, end - 8) ^ pattern;

        if diff != 0 {
            return Some(end - 8 + 7 - (diff.leading_zeros() / 8) as usize);
        }

        end -= 8;
    }

    (from..end).rev().find(|&j| bytes[j] != fill)
}

/// Dispatches to AVX2 for long spans and to 64-bit words otherwise.
fn rfind_byte_ne(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    debug_assert!(from <= to && to <= bytes.len());

    #[cfg(target_arch = "x86_64")]
    if to - from >= 64 && is_x86_feature_detected!("avx2") {
        // SAFETY: AVX2 was detected at runtime and `to <= bytes.len()`.
        return unsafe { rfind_byte_ne_avx2(bytes, from, to, fill) };
    }

    rfind_byte_ne_scalar(bytes, from, to, fill)
}

/// AVX2 version of [`rfind_byte_ne_scalar`].
///
/// # Safety
///
/// The CPU must support AVX2 and `to <= bytes.len()`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn rfind_byte_ne_avx2(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    use std::arch::x86_64::{
        __m256i, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
    };

    let pattern = _mm256_set1_epi8(fill.cast_signed());
    let mut end = to;

    while end - from >= 32 {
        let at = end - 32;
        // SAFETY: the loop condition guarantees 32 readable bytes at `at`, and
        // `_mm256_loadu_si256` supports unaligned addresses.
        #[allow(clippy::cast_ptr_alignment)]
        let v = unsafe { _mm256_loadu_si256(bytes.as_ptr().add(at).cast::<__m256i>()) };
        let equal = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, pattern)).cast_unsigned();

        if equal != u32::MAX {
            let neq = !equal;
            let last = 31 - neq.leading_zeros() as usize;
            return Some(at + last);
        }

        end = at;
    }

    rfind_byte_ne_scalar(bytes, from, end, fill)
}

/// AVX2 version of [`find_byte_ne_scalar`]
///
/// # Safety
///
/// The CPU must support AVX2 and `to <= bytes.len()`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn find_byte_ne_avx2(
    bytes: &[u8],
    from: usize,
    to: usize,
    fill: u8,
) -> Option<usize> {
    use std::arch::x86_64::{
        __m256i, _mm256_cmpeq_epi8, _mm256_loadu_si256, _mm256_movemask_epi8, _mm256_set1_epi8,
    };

    let pattern = _mm256_set1_epi8(fill.cast_signed());
    let mut i = from;

    while to - i >= 32 {
        // SAFETY: the loop condition guarantee 32 readable bytes at `i`, and
        // `_mm256_loadu_si256` supports unaligned addresses
        #[allow(clippy::cast_ptr_alignment)]
        let v = unsafe { _mm256_loadu_si256(bytes.as_ptr().add(i).cast::<__m256i>()) };
        let equal = _mm256_movemask_epi8(_mm256_cmpeq_epi8(v, pattern)).cast_unsigned();

        if equal != u32::MAX {
            return Some(i + (!equal).trailing_zeros() as usize);
        }

        i += 32;
    }

    find_byte_ne_scalar(bytes, i, to, fill)
}

////////////////////////////////////////////////////////////////////////////////
// Compressed search
////////////////////////////////////////////////////////////////////////////////

impl Container {
    fn find_set(
        &self,
        from: u32,
        to: u32,
    ) -> Option<u32> {
        match self {
            Self::Array(array) => {
                let i = array.partition_point(|&v| u32::from(v) < from);

                array.get(i).map(|&v| u32::from(v)).filter(|&v| v < to)
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| u32::from(r.last) < from);
                let pos = u32::from(runs.get(i)?.start).max(from);

                (pos < to).then_some(pos)
            }
            Self::Bits { words, .. } => scan_words_fwd(words, from, to, false),
        }
    }

    fn find_clear(
        &self,
        from: u32,
        to: u32,
    ) -> Option<u32> {
        match self {
            Self::Array(array) => {
                let mut i = array.partition_point(|&v| u32::from(v) < from);
                let mut pos = from;

                while array.get(i).is_some_and(|&v| u32::from(v) == pos) {
                    pos += 1;
                    i += 1;
                }

                (pos < to).then_some(pos)
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| u32::from(r.last) < from);

                // Runs never touch, so the bit after a run is clear.
                let pos = match runs.get(i) {
                    Some(r) if u32::from(r.start) <= from => u32::from(r.last) + 1,
                    _ => from,
                };

                (pos < to).then_some(pos)
            }
            Self::Bits { words, .. } => scan_words_fwd(words, from, to, true),
        }
    }

    fn rfind_set(
        &self,
        from: u32,
        to: u32,
    ) -> Option<u32> {
        match self {
            Self::Array(array) => {
                let i = array.partition_point(|&v| u32::from(v) < to);
                let v = u32::from(array[i.checked_sub(1)?]);

                (v >= from).then_some(v)
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| u32::from(r.start) < to);
                let run = runs[i.checked_sub(1)?];
                let pos = u32::from(run.last).min(to - 1);

                (pos >= from).then_some(pos)
            }
            Self::Bits { words, .. } => scan_words_rev(words, from, to, false),
        }
    }

    fn rfind_clear(
        &self,
        from: u32,
        to: u32,
    ) -> Option<u32> {
        match self {
            Self::Array(array) => {
                let mut i = array.partition_point(|&v| u32::from(v) < to);
                let mut pos = to - 1;

                while i > 0 && u32::from(array[i - 1]) == pos {
                    i -= 1;
                    // `None` means every bit down to offset 0 is set.
                    pos = pos.checked_sub(1)?;
                }

                (pos >= from).then_some(pos)
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| u32::from(r.start) < to);
                let pos = match i.checked_sub(1).map(|j| runs[j]) {
                    Some(r) if u32::from(r.last) >= to - 1 => u32::from(r.start).checked_sub(1)?,
                    _ => to - 1,
                };

                (pos >= from).then_some(pos)
            }
            Self::Bits { words, .. } => scan_words_rev(words, from, to, true),
        }
    }
}

impl CompressedBitmap {
    /// Finds the first set bit in `[start, end)` without decompressing.
    #[must_use]
    pub fn find_first_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = self.search_range(start, end)?;
        let first = self.chunks.partition_point(|c| c.key < start / CHUNK_BITS);

        for chunk in &self.chunks[first..] {
            let base = chunk.key * CHUNK_BITS;

            if base >= end {
                break;
            }

            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            if let Some(pos) = chunk.container.find_set(from, to) {
                return Some(base + pos as usize);
            }
        }

        None
    }

    /// Finds the first clear bit in `[start, end)` without decompressing.
    #[must_use]
    pub fn find_first_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = self.search_range(start, end)?;
        let mut key = start / CHUNK_BITS;
        let mut idx = self.chunks.partition_point(|c| c.key < key);

        loop {
            let base = key * CHUNK_BITS;

            if base >= end {
                return None;
            }

            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            match self.chunks.get(idx) {
                Some(chunk) if chunk.key == key => {
                    if let Some(pos) = chunk.container.find_clear(from, to) {
                        return Some(base + pos as usize);
                    }

                    idx += 1;
                }
                _ => return Some(base + from as usize),
            }

            key += 1;
        }
    }

    /// Finds the last set bit in `[start, end)` without decompressing.
    #[must_use]
    pub fn find_last_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = self.search_range(start, end)?;
        let upper = self
            .chunks
            .partition_point(|c| c.key <= (end - 1) / CHUNK_BITS);

        for chunk in self.chunks[..upper].iter().rev() {
            let base = chunk.key * CHUNK_BITS;

            if base + CHUNK_BITS <= start {
                break;
            }

            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            if let Some(pos) = chunk.container.rfind_set(from, to) {
                return Some(base + pos as usize);
            }
        }

        None
    }

    /// Finds the last clear bit in `[start, end)` without decompressing.
    #[must_use]
    pub fn find_last_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = self.search_range(start, end)?;
        let lowest = start / CHUNK_BITS;
        let mut key = (end - 1) / CHUNK_BITS;
        let mut idx = self.chunks.partition_point(|c| c.key <= key);

        loop {
            let base = key * CHUNK_BITS;
            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            match idx.checked_sub(1).map(|i| &self.chunks[i]) {
                Some(chunk) if chunk.key == key => {
                    if let Some(pos) = chunk.container.rfind_clear(from, to) {
                        return Some(base + pos as usize);
                    }

                    idx -= 1;
                }
                _ => return Some(base + to as usize - 1),
            }

            if key == lowest {
                return None;
            }

            key -= 1;
        }
    }

    /// Returns the lowest set bit. The chunk is found in `O(1)`.
    #[must_use]
    pub fn first_set(&self) -> Option<usize> {
        let chunk = self.chunks.first()?;
        let pos = chunk.container.find_set(0, CHUNK_BITS as u32)?;

        Some(chunk.key * CHUNK_BITS + pos as usize)
    }

    /// Returns the highest set bit. The chunk is found in `O(1)`.
    #[must_use]
    pub fn last_set(&self) -> Option<usize> {
        let chunk = self.chunks.last()?;
        let pos = chunk.container.rfind_set(0, CHUNK_BITS as u32)?;

        Some(chunk.key * CHUNK_BITS + pos as usize)
    }

    /// Clamps `end` to the length; `None` when the range is empty.
    fn search_range(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = end.min(self.bit_len());

        (start < end).then_some(end)
    }
}

impl AdaptiveBitmap {
    /// Finds the first set bit in `[start, end]`.
    #[must_use]
    pub fn find_first_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        match &self.repr {
            Repr::Dense(dense) => find_first_set_bytes(dense.as_bytes(), start, end),
            Repr::Compressed(packed) => packed.find_first_set(start, end),
        }
    }

    /// Finds the first clear bit in `[start, end]`.
    #[must_use]
    pub fn find_first_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        match &self.repr {
            Repr::Dense(dense) => find_first_clear_bytes(dense.as_bytes(), start, end),
            Repr::Compressed(packed) => packed.find_first_clear(start, end),
        }
    }

    /// Finds the last set bit in `[start, end]`.
    #[must_use]
    pub fn find_last_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        match &self.repr {
            Repr::Dense(dense) => find_last_set_bytes(dense.as_bytes(), start, end),
            Repr::Compressed(packed) => packed.find_last_set(start, end),
        }
    }

    /// Finds the last clear bit in `[start, end]`.
    #[must_use]
    pub fn find_last_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        match &self.repr {
            Repr::Dense(dense) => find_last_clear_bytes(dense.as_bytes(), start, end),
            Repr::Compressed(packed) => packed.find_last_clear(start, end),
        }
    }
}

/// First match in `[from, to]` of 64 536-bit word array (LSB-first), where
/// `invert` searches for clear bits. Requires `from < to <= 65536`.
fn scan_words_fwd(
    words: &Words,
    from: u32,
    to: u32,
    invert: bool,
) -> Option<u32> {
    let flip = if invert { !0u64 } else { 0 };
    let first = (from / 64) as usize;
    let last = ((to - 1) / 64) as usize;

    for (i, word) in words.iter().enumerate().take(last + 1).skip(first) {
        let mut w = *word ^ flip;

        if i == first {
            w &= !0u64 << (from % 64);
        }
        if i == last {
            w &= !0u64 >> (63 - (to - 1) % 64);
        }
        if w != 0 {
            return Some(i as u32 * 64 + w.trailing_zeros());
        }
    }

    None
}

/// Last match in `[from, to)`; see [`scan_words_fwd`].
fn scan_words_rev(
    words: &Words,
    from: u32,
    to: u32,
    invert: bool,
) -> Option<u32> {
    let flip = if invert { !0u64 } else { 0 };
    let first = (from / 64) as usize;
    let last = ((to - 1) / 64) as usize;

    for i in (first..=last).rev() {
        let mut w = words[i] ^ flip;

        if i == first {
            w &= !0u64 << (from % 64);
        }
        if i == last {
            w &= !0u64 >> (63 - (to - 1) % 64);
        }
        if w != 0 {
            return Some(i as u32 * 64 + 63 - w.leading_zeros());
        }
    }

    None
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn patterned_bytes(
        seed: u64,
        len: usize,
    ) -> Vec<u8> {
        let mut state = seed;
        let mut bytes = Vec::with_capacity(len);

        while bytes.len() < len {
            let run = 1 + next(&mut state) % 300;
            let kind = next(&mut state) % 3;

            for _ in 0..run.min(len - bytes.len()) {
                bytes.push(match kind {
                    0 => 0x00,
                    1 => 0xFF,
                    _ => next(&mut state) as u8,
                });
            }
        }

        bytes
    }

    fn bit(
        bytes: &[u8],
        i: usize,
    ) -> bool {
        bytes[i / 8] >> (7 - i % 8) & 1 == 1
    }

    fn naive(
        bytes: &[u8],
        start: usize,
        end: usize,
        target: bool,
        forward: bool,
    ) -> Option<usize> {
        let end = end.min(bytes.len() * 8);
        let mut range = start..end.max(start);

        if forward {
            range.find(|&i| bit(bytes, i) == target)
        } else {
            range.rfind(|&i| bit(bytes, i) == target)
        }
    }

    #[test]
    fn test_dense_matches_naive() {
        for seed in 1..=4 {
            let bytes = patterned_bytes(seed, 700);
            let packed = CompressedBitmap::from_bytes(&bytes);
            let mut state = seed * 977;

            for _ in 0..2_000 {
                let start = next(&mut state) % (bytes.len() * 8 + 40);
                let end = start + next(&mut state) % (bytes.len() * 8);

                let expect = [
                    naive(&bytes, start, end, true, true),
                    naive(&bytes, start, end, false, true),
                    naive(&bytes, start, end, true, false),
                    naive(&bytes, start, end, false, false),
                ];

                assert_eq!(find_first_set_bytes(&bytes, start, end), expect[0]);
                assert_eq!(find_first_clear_bytes(&bytes, start, end), expect[1]);
                assert_eq!(find_last_set_bytes(&bytes, start, end), expect[2]);
                assert_eq!(find_last_clear_bytes(&bytes, start, end), expect[3]);
                assert_eq!(packed.find_first_set(start, end), expect[0]);
                assert_eq!(packed.find_first_clear(start, end), expect[1]);
                assert_eq!(packed.find_last_set(start, end), expect[2]);
                assert_eq!(packed.find_last_clear(start, end), expect[3]);
            }
        }
    }

    #[test]
    fn test_compressed_matches_dense_across_chunks() {
        for seed in 1..=3 {
            let bytes = patterned_bytes(seed, 30_000);
            let packed = CompressedBitmap::from_bytes(&bytes);
            let mut state = seed * 31;

            for _ in 0..1_000 {
                let start = next(&mut state) % (bytes.len() * 8 + 100);
                let end = start + next(&mut state) % 400_000;

                assert_eq!(
                    packed.find_first_set(start, end),
                    find_first_set_bytes(&bytes, start, end)
                );
                assert_eq!(
                    packed.find_first_clear(start, end),
                    find_first_clear_bytes(&bytes, start, end)
                );
                assert_eq!(
                    packed.find_last_set(start, end),
                    find_last_set_bytes(&bytes, start, end)
                );
                assert_eq!(
                    packed.find_last_clear(start, end),
                    find_last_clear_bytes(&bytes, start, end)
                );
            }
        }
    }

    #[test]
    fn test_full_chunks_and_single_hole() {
        let mut packed = CompressedBitmap::new();

        for bit in 0..200_000 {
            packed.set_bit(bit, true);
        }

        assert_eq!(packed.find_first_clear(0, 200_000), None);
        assert_eq!(packed.find_last_clear(0, 200_000), None);

        packed.set_bit(150_000, false);

        assert_eq!(packed.find_first_clear(0, 200_000), Some(150_000));
        assert_eq!(packed.find_last_clear(0, 200_000), Some(150_000));
        assert_eq!(packed.first_set(), Some(0));
        assert_eq!(packed.last_set(), Some(199_999));
    }

    #[test]
    fn test_sparse_far_bit() {
        let mut bitmap = AdaptiveBitmap::new();

        bitmap.set_bit(1 << 30, true);

        assert!(bitmap.is_compressed());
        assert_eq!(bitmap.find_first_set(0, usize::MAX), Some(1 << 30));
        assert_eq!(bitmap.find_last_set(0, usize::MAX), Some(1 << 30));
        assert_eq!(
            bitmap.find_first_clear(1 << 30, usize::MAX),
            Some((1 << 30) + 1)
        );
    }
}
