//! Bitmap Compressed.

#![allow(dead_code)]

use std::{
    cmp::Ordering,
    mem,
    ops::{BitAnd, BitOr, BitXor, Not},
};

use crate::Bitmap;

const CHUNK_BITS: usize = 1 << 16;
const CHUNK_BYTES: usize = CHUNK_BITS / 8;
const WORDS: usize = CHUNK_BITS / 64;
const BITS_SHRINK: u32 = 3072;
const RUNS_MAX: usize = 2048;

/// Largest array container: beyond this a bitmap is not bigger.
const ARRAY_MAX: usize = 4096;

type Words = [u64; WORDS];

#[derive(Debug, Clone)]
enum Container {
    Array(Vec<u16>),                       // 2 bit on byte
    Bits { words: Box<Words>, card: u32 }, // 8192 bytes
    Runs(Vec<Run>),                        // 4 byte on range
}

#[derive(Debug, Clone, Copy)]
struct Run {
    start: u16,
    last: u16,
}

#[derive(Debug, Clone)]
struct Chunk {
    key: usize,
    container: Container,
}

/// Compressed bitmap with the same bit addressing as [`Bitmap`].
#[derive(Debug, Clone, Default)]
pub struct CompressedBitmap {
    /// Logical length in bytes
    len: usize,

    /// Non-empty chunks sorted bye key
    chunks: Vec<Chunk>,
}

impl Container {
    fn set(
        &mut self,
        v: u16,
        value: bool,
    ) -> bool {
        match self {
            Self::Array(array) => match array.binary_search(&v) {
                Ok(i) => {
                    if !value {
                        array.remove(i);
                    }
                    true
                }
                Err(i) => {
                    if value {
                        array.insert(i, v);
                    }

                    false
                }
            },
            Self::Bits { words, card } => {
                let word = &mut words[usize::from(v) / 64];
                let mask = 1u64 << (v % 64);
                let old = *word & mask != 0;

                if old != value {
                    *word ^= mask;

                    if value {
                        *card += 1;
                    } else {
                        *card -= 1;
                    }
                }

                old
            }
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| r.last < v);
                let old = runs.get(i).is_some_and(|r| r.start <= v);

                if value && !old {
                    let joins_left = i > 0 && u32::from(runs[i - 1].last) + 1 == u32::from(v);
                    let joins_right = runs
                        .get(i)
                        .is_some_and(|r| u32::from(v) + 1 == u32::from(r.start));

                    match (joins_left, joins_right) {
                        (true, true) => {
                            runs[i - 1].last = runs[i].last;
                            runs.remove(i);
                        }
                        (true, false) => runs[i - 1].last = v,
                        (false, true) => runs[i].start = v,
                        (false, false) => runs.insert(i, Run { start: v, last: v }),
                    }
                } else if !value && old {
                    let Run { start, last } = runs[i];

                    if start == last {
                        runs.remove(i);
                    } else if v == start {
                        runs[i].start += 1;
                    } else if v == last {
                        runs[i].last -= 1;
                    } else {
                        runs[i].last = v - 1;

                        runs.insert(i + 1, Run { start: v + 1, last });
                    }
                }
                old
            }
        }
    }

    /// Switches representation once thecurrent one stops paying off.
    fn rebalance(&mut self) {
        let (full, stale) = match self {
            Self::Array(array) => (false, array.len() > ARRAY_MAX),
            Self::Bits { card, .. } => (*card as usize == CHUNK_BITS, *card <= BITS_SHRINK),
            Self::Runs(runs) => (false, runs.len() > RUNS_MAX),
        };

        if full {
            *self = Self::Runs(vec![Run {
                start: 0,
                last: u16::MAX,
            }]);
        } else if stale {
            self.optimize();
        }
    }

    fn optimize(&mut self) {
        if let Some(best) = Self::from_words(&self.to_words()) {
            *self = best;
        }
    }

    /// Counts set bits in `[from, to]`, where `from < to <= 65536`.
    fn count_range(
        &self,
        from: u32,
        to: u32,
    ) -> usize {
        match self {
            Self::Array(array) => {
                array.partition_point(|&v| u32::from(v) < to)
                    - array.partition_point(|&v| u32::from(v) < from)
            }
            Self::Bits { words, .. } => {
                let first = from as usize / 64;
                let last = (to as usize - 1) / 64;

                (first..=last)
                    .map(|i| {
                        let mut w = words[i];
                        if i == first {
                            w &= !0u64 << (from % 64);
                        }
                        if i == last {
                            w &= !0u64 >> (63 - (to - 1) % 64);
                        }
                        w.count_ones() as usize
                    })
                    .sum()
            }
            Self::Runs(runs) => runs
                .iter()
                .map(|r| {
                    let start = u32::from(r.start).max(from);
                    let end = (u32::from(r.last) + 1).min(to);

                    end.saturating_sub(start) as usize
                })
                .sum(),
        }
    }

    /// Picks the smallest representation. Returns `None` for an empty chunk.
    fn from_words(words: &Words) -> Option<Self> {
        let mut card = 0usize;
        let mut runs = 0usize;
        let mut carry = 0u64;

        for &w in words {
            card += w.count_ones() as usize;
            runs += (w & !((w << 1) | carry)).count_ones() as usize;
            carry = w >> 63;
        }

        if card == 0 {
            return None;
        }

        let array_bytes = if card <= ARRAY_MAX {
            card * 2
        } else {
            usize::MAX
        };
        let run_bytes = runs * mem::size_of::<Run>();

        Some(if array_bytes <= run_bytes && array_bytes <= CHUNK_BYTES {
            let mut array = Vec::with_capacity(card);

            for_each_one(words, |v| array.push(v));

            Self::Array(array)
        } else if run_bytes < CHUNK_BYTES {
            let mut out: Vec<Run> = Vec::with_capacity(runs);

            for_each_one(words, |v| match out.last_mut() {
                Some(run) if u32::from(run.last) + 1 == u32::from(v) => run.last = v,
                _ => out.push(Run { start: v, last: v }),
            });

            Self::Runs(out)
        } else {
            Self::Bits {
                words: Box::new(*words),
                card: card as u32,
            }
        })
    }

    fn to_words(&self) -> Box<Words> {
        let mut words = Box::new([0u64; WORDS]);

        match self {
            Self::Array(array) => {
                for &v in array {
                    words[usize::from(v) / 64] |= 1 << (v % 64);
                }
            }
            Self::Bits { words: bits, .. } => words.copy_from_slice(&bits[..]),
            Self::Runs(runs) => {
                for run in runs {
                    set_range(&mut words, run.start.into(), run.last.into());
                }
            }
        }

        words
    }

    fn contains(
        &self,
        v: u16,
    ) -> bool {
        match self {
            Self::Array(array) => array.binary_search(&v).is_ok(),
            Self::Bits { words, .. } => words[usize::from(v) / 64] & (1 << (v % 64)) != 0,
            Self::Runs(runs) => {
                let i = runs.partition_point(|r| r.last < v);

                runs.get(i).is_some_and(|r| r.start <= v)
            }
        }
    }

    const fn is_empty(&self) -> bool {
        match self {
            Self::Array(array) => array.is_empty(),
            Self::Bits { card, .. } => *card == 0,
            Self::Runs(runs) => runs.is_empty(),
        }
    }
}

impl CompressedBitmap {
    /// Creates an empty bitmap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            len: 0,
            chunks: Vec::new(),
        }
    }

    /// Compresses a dense byte buffer.
    #[must_use]
    pub fn from_bytes(bytes: &[u8]) -> Self {
        let mut chunks = Vec::new();

        for (key, block) in bytes.chunks(CHUNK_BYTES).enumerate() {
            if block.iter().all(|&b| b == 0) {
                continue;
            }

            let mut words = [0u64; WORDS];

            for (i, &byte) in block.iter().enumerate() {
                // Bytes are MSB-first, words are LSB-first
                words[i / 8] |= u64::from(byte.reverse_bits()) << (8 * (i % 8));
            }

            if let Some(container) = Container::from_words(&words) {
                chunks.push(Chunk { key, container });
            }
        }

        Self {
            len: bytes.len(),
            chunks,
        }
    }

    /// Sets a bit and returns its previous value.
    pub fn set_bit(
        &mut self,
        bit_offset: usize,
        value: bool,
    ) -> bool {
        self.len = self.len.max(bit_offset / 8 + 1);
        let key = bit_offset / CHUNK_BITS;
        let low = bit_offset as u16;

        match self.find(key) {
            Ok(i) => {
                let container = &mut self.chunks[i].container;
                let old = container.set(low, value);

                if container.is_empty() {
                    self.chunks.remove(i);
                } else if old != value {
                    container.rebalance();
                }

                old
            }
            Err(i) => {
                if value {
                    let container = Container::Array(vec![low]);
                    self.chunks.insert(i, Chunk { key, container });
                }

                false
            }
        }
    }

    /// Returns the logical length in bits.
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.len.saturating_mul(8)
    }

    /// Returns a bit; offsets beyond the length read as `false`.
    #[must_use]
    pub fn get_bit(
        &self,
        bit_offset: usize,
    ) -> bool {
        self.find(bit_offset / CHUNK_BITS)
            .is_ok_and(|i| self.chunks[i].container.contains(bit_offset as u16))
    }

    /// Counts set bits in the half-open range `[start, end]`.
    #[must_use]
    pub fn bitcount(
        &self,
        start: usize,
        end: usize,
    ) -> usize {
        let end = end.min(self.bit_len());

        if start >= end {
            return 0;
        }

        let first = self.chunks.partition_point(|c| c.key < start / CHUNK_BITS);
        let mut count = 0;

        for chunk in &self.chunks[first..] {
            let base = chunk.key * CHUNK_BITS;

            if base >= end {
                break;
            }

            let from = start.saturating_sub(base) as u32;
            let to = (end - base).min(CHUNK_BITS) as u32;

            count += chunk.container.count_range(from, to);
        }

        count
    }

    /// Decompresses bytes starting at `offset` into `out`.
    ///
    /// Only the check overlapping the requested window are expanded.
    pub fn read_bytes(
        &self,
        offset: usize,
        out: &mut [u8],
    ) {
        out.fill(0);

        let end = offset.saturating_add(out.len());
        let first = self
            .chunks
            .partition_point(|c| c.key < offset / CHUNK_BYTES);

        for chunk in &self.chunks[first..] {
            let base = chunk.key * CHUNK_BYTES;

            if base >= end {
                break;
            }

            let words = chunk.container.to_words();

            for pos in offset.max(base)..end.min(base + CHUNK_BYTES) {
                let i = pos - base;

                out[pos - offset] = ((words[i / 8] >> (8 * (i % 8))) as u8).reverse_bits();
            }
        }
    }

    /// Materializes the dense representation.
    #[must_use]
    pub fn to_dense(&self) -> Bitmap {
        let mut bytes = vec![0; self.len];

        self.read_bytes(0, &mut bytes);

        Bitmap {
            bytes,
            strategy: None,
        }
    }

    /// Re-analyzes every chunk and releases unused capacity.
    pub fn optimize(&mut self) {
        for chunk in &mut self.chunks {
            chunk.container.optimize();
        }

        self.chunks.shrink_to_fit();
    }

    fn find(
        &self,
        key: usize,
    ) -> Result<usize, usize> {
        self.chunks.binary_search_by_key(&key, |c| c.key)
    }

    /// Merges two chunk lists. `keep_unpaired` is true for OR and XOR, where a
    /// chunk present on one side only is copied as is.
    fn combine(
        &self,
        rhs: &Self,
        len: usize,
        keep_unpaired: bool,
        op: fn(u64, u64) -> u64,
    ) -> Self {
        let (mut a, mut b) = (self.chunks.as_slice(), rhs.chunks.as_slice());
        let mut chunks = Vec::new();

        while let (Some(x), Some(y)) = (a.first(), b.first()) {
            match x.key.cmp(&y.key) {
                Ordering::Less => {
                    if keep_unpaired {
                        chunks.push(x.clone());
                    }

                    a = &a[1..];
                }
                Ordering::Greater => {
                    if keep_unpaired {
                        chunks.push(y.clone());
                    }

                    b = &b[1..];
                }
                Ordering::Equal => {
                    let mut words = x.container.to_words();
                    let other = y.container.to_words();

                    for (w, &o) in words.iter_mut().zip(other.iter()) {
                        *w = op(*w, o);
                    }

                    if let Some(container) = Container::from_words(&words) {
                        chunks.push(Chunk {
                            key: x.key,
                            container,
                        });
                    }

                    a = &a[1..];
                    b = &b[1..];
                }
            }
        }

        if keep_unpaired {
            chunks.extend_from_slice(a);
            chunks.extend_from_slice(b);
        }

        Self { len, chunks }
    }
}

impl From<&Bitmap> for CompressedBitmap {
    fn from(bitmap: &Bitmap) -> Self {
        Self::from_bytes(bitmap.as_bytes())
    }
}

impl PartialEq for CompressedBitmap {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        self.len == other.len
            && self.chunks.len() == other.chunks.len()
            && self
                .chunks
                .iter()
                .zip(&other.chunks)
                .all(|(a, b)| a.key == b.key && a.container.to_words() == b.container.to_words())
    }
}

impl Eq for CompressedBitmap {}

impl BitAnd for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitand(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.min(rhs.len), false, |a, b| a & b)
    }
}

impl BitOr for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitor(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.max(rhs.len), true, |a, b| a | b)
    }
}

impl BitXor for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn bitxor(
        self,
        rhs: Self,
    ) -> Self::Output {
        self.combine(rhs, self.len.max(rhs.len), true, |a, b| a ^ b)
    }
}

impl Not for &CompressedBitmap {
    type Output = CompressedBitmap;

    fn not(self) -> Self::Output {
        let mut chunks = Vec::new();

        for key in 0..self.len.div_ceil(CHUNK_BYTES) {
            let bits = (self.len - key * CHUNK_BYTES).min(CHUNK_BYTES) * 8;
            let container = match self.find(key) {
                Err(_) => Some(Container::Runs(vec![Run {
                    start: 0,
                    last: (bits - 1) as u16,
                }])),
                Ok(i) => {
                    let mut words = self.chunks[i].container.to_words();

                    for w in words.iter_mut() {
                        *w = !*w;
                    }

                    if bits < CHUNK_BITS {
                        let (index, rest) = (bits / 64, bits % 64);

                        words[index] &= (1u64 << rest) - 1;
                        words[index + 1..].fill(0);
                    }

                    Container::from_words(&words)
                }
            };

            if let Some(container) = container {
                chunks.push(Chunk { key, container });
            }
        }

        CompressedBitmap {
            len: self.len,
            chunks,
        }
    }
}

fn set_range(
    words: &mut Words,
    start: usize,
    last: usize,
) {
    let (a, b) = (start / 64, last / 64);
    let low = !0u64 << (start % 64);
    let high = !0u64 >> (63 - last % 64);

    if a == b {
        words[a] |= low & high;
    } else {
        words[a] |= low;
        words[a + 1..b].fill(!0);
        words[b] |= high;
    }
}

fn for_each_one(
    words: &Words,
    mut f: impl FnMut(u16),
) {
    for (i, &word) in words.iter().enumerate() {
        let mut rest = word;

        while rest != 0 {
            f((i * 64 + rest.trailing_zeros() as usize) as u16);
            rest &= rest - 1;
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    // Small deterministic generator, so no extra dev-dependency is needed.
    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn random_pair(seed: u64) -> (Bitmap, CompressedBitmap) {
        let mut state = seed;
        let mut dense = Bitmap::new();
        let mut packed = CompressedBitmap::new();

        for _ in 0..3_000 {
            let start = next(&mut state) % 200_000;
            let width = 1 + next(&mut state) % 64;
            let value = next(&mut state).is_multiple_of(4);

            for bit in start..start + width {
                assert_eq!(packed.set_bit(bit, value), dense.set_bit(bit, value));
            }
        }

        (dense, packed)
    }

    #[test]
    fn test_matches_dense_model() {
        let (dense, mut packed) = random_pair(7);

        assert_eq!(packed.to_dense().bytes, dense.bytes);

        packed.optimize();

        assert_eq!(packed.to_dense().bytes, dense.bytes);
        assert_eq!(CompressedBitmap::from(&dense), packed);

        let mut state = 11;

        for _ in 0..500 {
            let a = next(&mut state) % 210_000;
            let b = next(&mut state) % 210_000;

            assert_eq!(packed.get_bit(a), dense.get_bit(a));
            assert_eq!(packed.bitcount(a, b), dense.bitcount(a, b));
        }
    }

    #[test]
    fn test_bit_operations_match_dense() {
        let (a, pa) = random_pair(1);
        let (b, pb) = random_pair(2);

        assert_eq!((&pa & &pb).to_dense().bytes, (&a & &b).bytes);
        assert_eq!((&pa | &pb).to_dense().bytes, (&a | &b).bytes);
        assert_eq!((&pa ^ &pb).to_dense().bytes, (&a ^ &b).bytes);
        assert_eq!((!&pa).to_dense().bytes, (!&a).bytes);
    }
}
