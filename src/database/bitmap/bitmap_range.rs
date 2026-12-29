//! Range operations and statistics for dense and compressed bitmap.

use crate::{
    database::{
        bitmap_compressed::{
            AdaptiveBitmap, Chunk, CompressedBitmap, Container, Repr, Run, Words, CHUNK_BITS, WORDS,
        },
        bitmap_error::OpsError,
        MAX_BITMAP_BYTES,
    },
    Bitmap,
};

/// A dense bitmap that would have to grow by more than this to cover a range is
/// compressed first, so a huge range never allocates a huge dense buffer.
const RANGE_COMPRESS_GAP: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeOp {
    Set,
    Clear,
    Flip,
}

impl Bitmap {
    /// Sets every bit in `[start, end]`, growing the bitmap to cover `end`.
    ///
    /// # Errors
    ///
    /// - [`OpsError::ResultTooLarge`] if the growth would exceed the size
    ///   limit; the bitmap is untouched then.
    pub fn set_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.range_op(start, end, RangeOp::Set)
    }

    /// Clears every bit in `[start, end]`. The bitmap never grows; the part of
    /// the range past its length is ignored.
    pub fn clear_range(
        &mut self,
        start: usize,
        end: usize,
    ) {
        let _ = self.range_op(start, end, RangeOp::Clear);
    }

    /// Inverts every bit in `[start, end]`, growing would exceed the size
    /// limit; the bitmap is untouched then.
    ///
    /// # Errors
    ///
    /// - [`OpsError::ResultTooLarge`] if the growth would exceed the size
    ///   limit; the bitmap is untouched then.
    pub fn flip_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.range_op(start, end, RangeOp::Flip)
    }

    fn range_op(
        &mut self,
        start: usize,
        end: usize,
        op: RangeOp,
    ) -> Result<(), OpsError> {
        let end = if op == RangeOp::Clear {
            end.min(self.bit_len())
        } else {
            end
        };
        if start >= end {
            return Ok(());
        }
        if op != RangeOp::Clear {
            let needed = end.div_ceil(8);

            if needed > self.bytes.len() {
                if needed > MAX_BITMAP_BYTES {
                    return Err(OpsError::ResultTooLarge {
                        requested_bytes: needed,
                        limit_bytes: MAX_BITMAP_BYTES,
                    });
                }

                self.bytes.resize(needed, 0);
            }
        }

        apply_bytes(&mut self.bytes, start, end, op);

        Ok(())
    }
}

impl CompressedBitmap {
    /// Sets every bit in `[start, end]`, growing the bitmap to cover `end`.
    ///
    /// # Errors
    ///
    /// - [`OpsError::ResultTooLarge`] if the growth would exceed the size
    ///   limit; the bitmap is untouched then.
    pub fn set_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.range_op(start, end, RangeOp::Set)
    }

    /// Clears every bit in `[start, end]`. Whole chunks inside the range are
    /// dropped. The bitmap never grows.
    pub fn clear_range(
        &mut self,
        start: usize,
        end: usize,
    ) {
        let _ = self.range_op(start, end, RangeOp::Clear);
    }

    /// Inverts every bit in `[start, end]`, growing the bitmap to cover `end`.
    ///
    /// # Errors
    ///
    /// - [`OpsError::ResultTooLarge`] if the growth would exceed the size
    ///   limit; the bitmap is untouched then.
    pub fn flip_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.range_op(start, end, RangeOp::Flip)
    }

    fn range_op(
        &mut self,
        start: usize,
        end: usize,
        op: RangeOp,
    ) -> Result<(), OpsError> {
        let end = if op == RangeOp::Clear {
            end.min(self.bit_len())
        } else {
            end
        };

        if start >= end {
            return Ok(());
        }

        if op != RangeOp::Clear {
            let needed = end.div_ceil(8);

            if needed > self.len && needed > MAX_BITMAP_BYTES {
                return Err(OpsError::ResultTooLarge {
                    requested_bytes: needed,
                    limit_bytes: MAX_BITMAP_BYTES,
                });
            }

            self.len = self.len.max(needed);
        }

        let first_key = start / CHUNK_BITS;
        let last_key = (end - 1) / CHUNK_BITS;
        let lo = self.chunks.partition_point(|c| c.key < first_key);
        let hi = self.chunks.partition_point(|c| c.key <= last_key);
        let middle: Vec<Chunk> = self.chunks.drain(lo..hi).collect();
        let mut rebuilt = Vec::new();

        if op == RangeOp::Clear {
            // Only existing chunks can change.
            for chunk in middle {
                let base = chunk.key * CHUNK_BITS;
                let from = start.saturating_sub(base);
                let to = (end - base).min(CHUNK_BITS);

                if let Some(container) = transform(Some(chunk.container), from, to, op) {
                    rebuilt.push(Chunk {
                        key: chunk.key,
                        container,
                    });
                }
            }
        } else {
            let mut existing = middle.into_iter().peekable();

            for key in first_key..=last_key {
                let container = if existing.peek().is_some_and(|c| c.key == key) {
                    existing.next().map(|c| c.container)
                } else {
                    None
                };
                let base = key * CHUNK_BITS;
                let from = start.saturating_sub(base);
                let to = (end - base).min(CHUNK_BITS);

                if let Some(container) = transform(container, from, to, op) {
                    rebuilt.push(Chunk { key, container });
                }
            }
        }

        self.chunks.splice(lo..lo, rebuilt).for_each(drop);

        Ok(())
    }
}

impl AdaptiveBitmap {
    /// Sets every bit in `[start, end)`, growing the bitmap to cover `end`.
    ///
    /// # Errors
    ///
    /// [`OpsError::ResultTooLarge`]; see [`Bitmap::set_range`].
    pub fn set_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.compress_before_growth(end);

        match &mut self.repr {
            Repr::Dense(dense) => dense.set_range(start, end),
            Repr::Compressed(packed) => packed.set_range(start, end),
        }
    }

    /// Clears every bit in `[start, end)`. The bitmap never grows.
    pub fn clear_range(
        &mut self,
        start: usize,
        end: usize,
    ) {
        match &mut self.repr {
            Repr::Dense(dense) => dense.clear_range(start, end),
            Repr::Compressed(packed) => packed.clear_range(start, end),
        }
    }

    /// Inverts every bit in `[start, end)`, growing the bitmap to cover `end`.
    ///
    /// # Errors
    ///
    /// [`OpsError::ResultTooLarge`]; see [`Bitmap::flip_range`].
    pub fn flip_range(
        &mut self,
        start: usize,
        end: usize,
    ) -> Result<(), OpsError> {
        self.compress_before_growth(end);

        match &mut self.repr {
            Repr::Dense(dense) => dense.flip_range(start, end),
            Repr::Compressed(packed) => packed.flip_range(start, end),
        }
    }

    fn compress_before_growth(
        &mut self,
        end: usize,
    ) {
        let needed = end.div_ceil(8);
        let compress = matches!(
            &self.repr,
            Repr::Dense(dense) if needed.saturating_sub(dense.bytes.len()) > RANGE_COMPRESS_GAP
        );

        if compress {
            if let Repr::Dense(dense) = &self.repr {
                let packed = CompressedBitmap::from(dense);

                self.repr = Repr::Compressed(packed);
            }
        }
    }
}

const fn apply_mask(
    byte: &mut u8,
    mask: u8,
    op: RangeOp,
) {
    match op {
        RangeOp::Set => *byte |= mask,
        RangeOp::Clear => *byte &= !mask,
        RangeOp::Flip => *byte ^= mask,
    }
}

/// Applies `op` to bits `[start, end]` of `bytes`; requires `start < end` and
/// `end <= bytes.len() * 8`.
fn apply_bytes(
    bytes: &mut [u8],
    start: usize,
    end: usize,
    op: RangeOp,
) {
    let first = start / 8;
    let last = (end - 1) / 8;
    let head = 0xFFu8 >> (start % 8);
    let tail = 0xFFu8 << (8 - (end - last * 8));

    if first == last {
        apply_mask(&mut bytes[first], head & tail, op);

        return;
    }

    apply_mask(&mut bytes[first], head, op);

    match op {
        RangeOp::Set => bytes[first + 1..last].fill(0xFF),
        RangeOp::Clear => bytes[first + 1..last].fill(0),
        RangeOp::Flip => {
            for byte in &mut bytes[first + 1..last] {
                *byte = !*byte;
            }
        }
    }

    apply_mask(&mut bytes[last], tail, op);
}

fn zero_words() -> Box<Words> {
    Box::new([0u64; WORDS])
}

fn full_container() -> Container {
    Container::Runs(vec![Run {
        start: 0,
        last: u16::MAX,
    }])
}

/// Applies `op` to bits `[from, to)` of one 65 536-bit chunk (LSB-first words).
fn apply_words(
    words: &mut Words,
    from: usize,
    to: usize,
    op: RangeOp,
) {
    let first = from / 64;
    let last = (to - 1) / 64;

    for (i, word) in words.iter_mut().enumerate().take(last + 1).skip(first) {
        let mut mask = !0u64;

        if i == first {
            mask &= !0u64 << (from % 64);
        }
        if i == last {
            mask &= !0u64 >> (63 - (to - 1) % 64);
        }

        *word = match op {
            RangeOp::Set => *word | mask,
            RangeOp::Clear => *word & !mask,
            RangeOp::Flip => *word ^ mask,
        };
    }
}

/// New contents of one chunk after `op` on bits `[from, to]`; `None` when the
/// chunk ends up empty. Whole-chunk cases do not touch any words.
fn transform(
    existing: Option<Container>,
    from: usize,
    to: usize,
    op: RangeOp,
) -> Option<Container> {
    let whole = from == 0 && to == CHUNK_BITS;

    match op {
        RangeOp::Set => {
            if whole {
                return Some(full_container());
            }

            let mut words = existing.map_or_else(zero_words, |c| c.to_words());

            apply_words(&mut words, from, to, op);
            Container::from_words(&words)
        }
        RangeOp::Clear => {
            let container = existing?;

            if whole {
                return None;
            }

            let mut words = container.to_words();

            apply_words(&mut words, from, to, op);
            Container::from_words(&words)
        }
        RangeOp::Flip => {
            if whole && existing.is_none() {
                return Some(full_container());
            }

            let mut words = existing.map_or_else(zero_words, |c| c.to_words());

            apply_words(&mut words, from, to, op);
            Container::from_words(&words)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        database::bitmap_compressed::{AdaptiveBitmap, CompressedBitmap},
        Bitmap,
    };

    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn patterned(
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

    fn bitmap(bytes: Vec<u8>) -> Bitmap {
        Bitmap {
            bytes,
            strategy: None,
        }
    }

    /// Per-bit reference with the documented growth rules.
    fn reference(
        bm: &mut Bitmap,
        start: usize,
        end: usize,
        op: RangeOp,
    ) {
        let end = if op == RangeOp::Clear {
            end.min(bm.bit_len())
        } else {
            end
        };

        for i in start..end {
            match op {
                RangeOp::Set => {
                    bm.set_bit(i, true);
                }
                RangeOp::Clear => {
                    bm.set_bit(i, false);
                }
                RangeOp::Flip => {
                    let value = bm.get_bit(i);

                    bm.set_bit(i, !value);
                }
            }
        }
    }

    fn apply_dense(
        bm: &mut Bitmap,
        start: usize,
        end: usize,
        op: RangeOp,
    ) {
        match op {
            RangeOp::Set => bm.set_range(start, end).unwrap(),
            RangeOp::Clear => bm.clear_range(start, end),
            RangeOp::Flip => bm.flip_range(start, end).unwrap(),
        }
    }

    #[test]
    fn test_dense_ranges_match_per_bit_reference() {
        let mut state = 5;

        for _ in 0..400 {
            let original = bitmap(patterned(
                next(&mut state) as u64,
                1 + next(&mut state) % 40,
            ));
            let start = next(&mut state) % 400;
            let end = start + next(&mut state) % 200;

            for op in [RangeOp::Set, RangeOp::Clear, RangeOp::Flip] {
                let mut fast = original.clone();
                let mut slow = original.clone();

                apply_dense(&mut fast, start, end, op);
                reference(&mut slow, start, end, op);

                assert_eq!(fast, slow, "{op:?} [{start}, {end})");
            }
        }
    }

    #[test]
    fn test_empty_and_inverted_ranges_are_noops() {
        let original = bitmap(vec![0b1010_1010, 0xFF]);
        let mut bm = original.clone();

        bm.set_range(5, 5).unwrap();
        bm.set_range(9, 3).unwrap();
        bm.flip_range(4, 4).unwrap();
        bm.clear_range(7, 2);

        assert_eq!(bm, original);
    }

    #[test]
    fn test_range_examples_and_growth() {
        let mut bm = Bitmap::new();

        bm.set_range(2, 14).unwrap();

        assert_eq!(bm.bytes, vec![0b0011_1111, 0b1111_1100]);

        bm.flip_range(0, 4).unwrap();

        assert_eq!(bm.bytes, vec![0b1100_1111, 0b1111_1100]);

        bm.clear_range(6, 100);

        assert_eq!(bm.bytes, vec![0b1100_1100, 0b0000_0000]);

        // clearing never grows
        let mut small = Bitmap::new();

        small.clear_range(0, 1000);

        assert_eq!(small.bytes, [] as [u8; 0]);

        // flipping grows
        small.flip_range(0, 10).unwrap();

        assert_eq!(small.bytes, vec![0xFF, 0b1100_0000]);
    }

    #[test]
    fn test_size_limit_is_checked_before_growth() {
        let limit_bits = MAX_BITMAP_BYTES * 8;
        let too_large = OpsError::ResultTooLarge {
            requested_bytes: MAX_BITMAP_BYTES + 1,
            limit_bytes: MAX_BITMAP_BYTES,
        };
        let mut dense = Bitmap::new();

        assert_eq!(dense.set_range(0, limit_bits + 1), Err(too_large));
        assert_eq!(dense.flip_range(0, limit_bits + 1), Err(too_large));
        assert_eq!(dense.bytes, [] as [u8; 0]);

        let mut packed = CompressedBitmap::new();

        assert_eq!(packed.set_range(0, limit_bits + 1), Err(too_large));
        assert_eq!(packed.byte_len(), 0);

        // exactly at the limit is fine for the compressed form, and cheap
        packed.set_range(0, limit_bits).unwrap();

        assert_eq!(packed.bitcount_all(), limit_bits);
        assert!(packed.memory_usage() < 4 * 1024 * 1024);
    }

    #[test]
    fn test_compressed_ranges_match_dense_across_chunks() {
        for seed in 1..=3u64 {
            let mut state = seed * 7919;
            let mut dense = Bitmap::new();
            let mut packed = CompressedBitmap::new();

            for _ in 0..60 {
                let start = next(&mut state) % 300_000;
                let end = start + next(&mut state) % 200_000;
                let op = match next(&mut state) % 3 {
                    0 => RangeOp::Set,
                    1 => RangeOp::Clear,
                    _ => RangeOp::Flip,
                };

                apply_dense(&mut dense, start, end, op);

                match op {
                    RangeOp::Set => packed.set_range(start, end).unwrap(),
                    RangeOp::Clear => packed.clear_range(start, end),
                    RangeOp::Flip => packed.flip_range(start, end).unwrap(),
                }

                assert_eq!(
                    packed.to_dense().bytes,
                    dense.bytes,
                    "seed {seed} {op:?} [{start}, {end})"
                );
            }
        }
    }

    #[test]
    fn test_whole_chunk_shortcuts() {
        let mut packed = CompressedBitmap::new();

        packed.set_range(0, CHUNK_BITS * 3).unwrap();

        assert_eq!(packed.stats().run_containers, 3);
        assert_eq!(packed.bitcount_all(), CHUNK_BITS * 3);

        packed.flip_range(CHUNK_BITS, CHUNK_BITS * 2).unwrap();

        assert_eq!(packed.stats().run_containers, 2);
        assert_eq!(packed.bitcount_all(), CHUNK_BITS * 2);

        packed.flip_range(CHUNK_BITS, CHUNK_BITS * 2).unwrap();

        assert_eq!(packed.bitcount_all(), CHUNK_BITS * 3);

        packed.clear_range(0, CHUNK_BITS * 3);

        assert_eq!(packed.bitcount_all(), 0);
        assert_eq!(packed.stats().run_containers, 0);
    }

    #[test]
    fn test_adaptive_ranges_and_huge_range_stays_compressed() {
        let mut state = 3;
        let mut adaptive = AdaptiveBitmap::new();
        let mut dense = Bitmap::new();

        for _ in 0..40 {
            let start = next(&mut state) % 5_000;
            let end = start + next(&mut state) % 3_000;

            adaptive.set_range(start, end).unwrap();
            dense.set_range(start, end).unwrap();
            adaptive.flip_range(start / 2, end / 2).unwrap();
            dense.flip_range(start / 2, end / 2).unwrap();
            adaptive.clear_range(start + 1, end);
            dense.clear_range(start + 1, end);
        }

        assert_eq!(adaptive.bitcount(0, usize::MAX), dense.bitcount_all());

        let huge_bits = MAX_BITMAP_BYTES * 8;
        let mut huge = AdaptiveBitmap::new();

        huge.set_range(0, huge_bits).unwrap();

        assert!(huge.is_compressed());
        assert_eq!(huge.bitcount(0, usize::MAX), huge_bits);
        assert!(huge.stats().memory_bytes < 4 * 1024 * 1024);
    }
}
