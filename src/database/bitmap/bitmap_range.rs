//! Range operations and statistics for dense and compressed bitmap.

use crate::{
    database::{bitmap_error::OpsError, MAX_BITMAP_BYTES},
    Bitmap,
};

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bitmap;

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
}
