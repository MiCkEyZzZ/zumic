//! Advanced bitwise operations for bitmaps.

use std::ops::{BitAndAssign, BitOrAssign, BitXorAssign};

use crate::{
    database::{bitmap_simd::bitcount_auto, error::OpsError, MAX_BITMAP_BYTES},
    Bitmap,
};

/// Bitmap at least this long are processed in parallel by the `parallel`
/// functions when the cargo feature in enabled.
pub const PARALLEL_MIN_BYTES: usize = 1 << 20;

/// Work unit of the parallel paths.
pub const PARALLEL_CHUNK_BYTES: usize = 256 * 1024;

/// Block size used to count combined bytes without allocating the result.
const COUNT_BLOCK_BYTES: usize = 4096;

/// Bitwise operation over bitmap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitOp {
    /// Bits set in every operand
    And,

    /// Bits set in at least one operand
    Or,

    /// Bits set in an odd number of operands
    Xor,

    /// Inverts a single operand
    Not,
}

/// Result length rule when the operands differ in length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LengthMode {
    /// Same as the operators: `AND` truncates, the rest pad with zeros
    #[default]
    Native,

    /// Pad with zeros to the longest operand for every operation
    Longest,
}

/// The three binary folds behind [`BitOp`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    And,
    Or,
    Xor,
}

impl BitOp {
    const fn fold(self) -> Option<Fold> {
        match self {
            Self::And => Some(Fold::And),
            Self::Or => Some(Fold::Or),
            Self::Xor => Some(Fold::Xor),
            Self::Not => None,
        }
    }
}

impl Bitmap {
    /// Applies `op` to any number of bitmaps; see [bitop].
    ///
    /// # Errors
    ///
    /// See [bitop].
    pub fn bitop(
        op: BitOp,
        inputs: &[&Self],
        mode: LengthMode,
    ) -> Result<Self, OpsError> {
        bitop(op, inputs, mode)
    }

    /// Applies `op` to `self` and `others` in place. `self` is the first
    /// operand and keeps its allocation when it does not have to grow.
    ///
    /// For [`BitOp::Not`], `others` must be empty.
    ///
    /// # Errors
    ///
    /// - See [`bitop`]; `self` is untouched on error.
    pub fn bitop_assign(
        &mut self,
        op: BitOp,
        others: &[&Self],
        mode: LengthMode,
    ) -> Result<(), OpsError> {
        let len = {
            let mut slices = Vec::with_capacity(others.len() + 1);

            slices.push(self.bytes.as_slice());
            slices.extend(others.iter().map(|b| b.bytes.as_slice()));

            plan(op, &slices, mode)?
        };

        self.bytes.resize(len, 0);

        match op.fold() {
            Some(fold) => {
                for other in others {
                    combine(&mut self.bytes, &other.bytes, fold);
                }
            }
            None => {
                for byte in &mut self.bytes {
                    *byte = !*byte;
                }
            }
        }

        Ok(())
    }

    /// Inverts every bit in place.
    pub fn not_in_place(&mut self) {
        for byte in &mut self.bytes {
            *byte = !*byte;
        }
    }

    /// In-place form of the operators, with their length rules.
    fn assign_native(
        &mut self,
        fold: Fold,
        rhs: &Self,
    ) {
        let len = match fold {
            Fold::And => self.bytes.len().min(rhs.bytes.len()),
            Fold::Or | Fold::Xor => self.bytes.len().max(rhs.bytes.len()),
        };

        self.bytes.resize(len, 0);

        combine(&mut self.bytes, &rhs.bytes, fold);
    }
}

impl Bitmap {
    /// Number of bit positions where `self` and `other` differ. The shorter
    /// bitmap is padded with zeros.
    #[must_use]
    pub fn hamming_distance(
        &self,
        other: &Self,
    ) -> usize {
        count_combined(&self.bytes, &other.bytes, |x, y| x ^ y, true, false)
    }

    /// Like [`Self::hamming_distance`], using threads for long bitmap when the
    /// `parallel` feature is enabled.
    #[must_use]
    pub fn hamming_distance_parallel(
        &self,
        other: &Self,
    ) -> usize {
        count_combined(&self.bytes, &other.bytes, |x, y| x ^ y, true, true)
    }
}

impl Bitmap {
    /// Shifts every bit `n` offers towards offset `0`, filling the end with
    /// zeros. Bits shifted past offset `0` are lost; the length is
    /// unchanged.
    pub fn shift_left(
        &mut self,
        n: usize,
    ) {
        shift_left_bytes(&mut self.bytes, n);
    }

    /// Shifts every bit `n` offsets towards the end, filling the start with
    /// zeros. Bits shifted past the end are lost; the length is unchanged.
    pub fn shift_right(
        &mut self,
        n: usize,
    ) {
        shift_right_bytes(&mut self.bytes, n);
    }

    /// Like [`Self::shift_left`], but the bits that fall off offset `0` wrap
    /// around to the end.
    pub fn rotate_left(
        &mut self,
        n: usize,
    ) {
        rotate_left_bytes(&mut self.bytes, n);
    }

    /// Like [`Self::shift_right`], but the bits that fall off the end wrap
    /// around to offset `0`.
    pub fn rotate_right(
        &mut self,
        n: usize,
    ) {
        let bits = self.bit_len();

        if bits > 0 {
            rotate_left_bytes(&mut self.bytes, bits - n % bits);
        }
    }
}

impl BitAndAssign<&Bitmap> for Bitmap {
    /// In-place `AND`, truncating to the shorter operand.
    fn bitand_assign(
        &mut self,
        rhs: &Bitmap,
    ) {
        self.assign_native(Fold::And, rhs);
    }
}

impl BitOrAssign<&Bitmap> for Bitmap {
    /// In-place `OR`, padding the shorter operand with zeros.
    fn bitor_assign(
        &mut self,
        rhs: &Bitmap,
    ) {
        self.assign_native(Fold::Or, rhs);
    }
}

impl BitXorAssign<&Bitmap> for Bitmap {
    fn bitxor_assign(
        &mut self,
        rhs: &Bitmap,
    ) {
        self.assign_native(Fold::Xor, rhs);
    }
}

/// Applies `op` to any number of bitmaps and returns a new bitmap.
///
/// # Errors
///
/// - [`OpsError::NoInputs`]
/// - [`OpsError::NotRequiresOneInput`]
/// - [`OpsError::ResultTooLarge`].
pub fn bitop(
    op: BitOp,
    inputs: &[&Bitmap],
    mode: LengthMode,
) -> Result<Bitmap, OpsError> {
    bitop_impl(op, inputs, mode, false).map(|(bitmap, _)| bitmap)
}

/// Like [`bitop`], but splits long results across threads when the `parallel`
/// feature is enabled. Without the feature it is the same as [`bitop`].
///
/// # Errors
///
/// - Same as [`bitop`].
pub fn bitop_parallel(
    op: BitOp,
    inputs: &[&Bitmap],
    mode: LengthMode,
) -> Result<Bitmap, OpsError> {
    bitop_impl(op, inputs, mode, true).map(|(bitmap, _)| bitmap)
}

/// Like [`bitop`], but writes into `out` and reuses its allocation. `out` is
/// left intouched on error.
///
/// # Errors
///
/// - Same as [`bitop`].
pub fn bitop_into(
    out: &mut Bitmap,
    op: BitOp,
    inputs: &[&Bitmap],
    mode: LengthMode,
) -> Result<(), OpsError> {
    let slices: Vec<&[u8]> = inputs.iter().map(|b| b.bytes.as_slice()).collect();
    let len = plan(op, &slices, mode)?;

    out.bytes.clear();
    out.bytes.resize(len, 0);

    run(&mut out.bytes, op, &slices, false);

    Ok(())
}

fn shift_left_bytes(
    bytes: &mut [u8],
    n: usize,
) {
    let len = bytes.len();

    if len == 0 || n == 0 {
        return;
    }
    if n >= len * 8 {
        bytes.fill(0);
        return;
    }

    let (bs, b) = (n / 8, n % 8);

    if b == 0 {
        bytes.copy_within(bs.., 0);
    } else {
        // Ascending order only reads bytes that are not overwritten yet.
        for i in 0..len - bs {
            let high = bytes[i + bs] << b;
            let low = if i + bs + 1 < len {
                bytes[i + bs + 1] >> (8 - b)
            } else {
                0
            };

            bytes[i] = high | low;
        }
    }

    bytes[len - bs..].fill(0);
}

fn shift_right_bytes(
    bytes: &mut [u8],
    n: usize,
) {
    let len = bytes.len();

    if len == 0 || n == 0 {
        return;
    }
    if n >= len * 8 {
        bytes.fill(0);
        return;
    }

    let (bs, b) = (n / 8, n % 8);

    if b == 0 {
        bytes.copy_within(..len - bs, bs);
    } else {
        // Descending order only reads bytes that are not overwritten yet.
        for i in (bs..len).rev() {
            let high = bytes[i - bs] >> b;
            let low = if i > bs {
                bytes[i - bs - 1] << (8 - b)
            } else {
                0
            };

            bytes[i] = high | low;
        }
    }

    bytes[..bs].fill(0);
}

fn rotate_left_bytes(
    bytes: &mut [u8],
    n: usize,
) {
    let len = bytes.len();

    if len == 0 {
        return;
    }

    let n = n % (len * 8);

    if n == 0 {
        return;
    }

    let (bs, b) = (n / 8, n % 8);

    bytes.rotate_left(bs);

    if b != 0 {
        let first = bytes[0];

        for i in 0..len - 1 {
            bytes[i] = (bytes[i] << b) | (bytes[i + 1] >> (8 - b));
        }
        bytes[len - 1] = (bytes[len - 1] << b) | (first >> (8 - b));
    }
}

fn combine(
    dst: &mut [u8],
    src: &[u8],
    fold: Fold,
) {
    let n = dst.len().min(src.len());
    let (head, tail) = dst.split_at_mut(n);

    match fold {
        Fold::And => {
            for (d, s) in head.iter_mut().zip(src) {
                *d &= *s;
            }

            tail.fill(0);
        }
        Fold::Or => {
            for (d, s) in head.iter_mut().zip(src) {
                *d |= *s;
            }
        }
        Fold::Xor => {
            for (d, s) in head.iter_mut().zip(src) {
                *d ^= *s;
            }
        }
    }
}

fn count_combined<F: Fn(u8, u8) -> u8 + Sync>(
    a: &[u8],
    b: &[u8],
    f: F,
    tail: bool,
    parallel: bool,
) -> usize {
    let n = a.len().min(b.len());
    #[cfg(feature = "parallel")]
    let body = if parallel && n >= PARALLEL_MIN_BYTES {
        use rayon::prelude::*;

        a[..n]
            .par_chunks(PARALLEL_CHUNK_BYTES)
            .zip(b[..n].par_chunks(PARALLEL_CHUNK_BYTES))
            .map(|(x, y)| count_body(x, y, &f))
            .sum::<usize>()
    } else {
        count_body(&a[..n], &b[..n], &f)
    };
    #[cfg(not(feature = "parallel"))]
    let body = {
        let _ = parallel;

        count_body(&a[..n], &b[..n], &f)
    };

    body + if tail { count_tail(a, b) } else { 0 }
}

fn count_body<F: Fn(u8, u8) -> u8>(
    a: &[u8],
    b: &[u8],
    f: &F,
) -> usize {
    let mut buf = [0u8; COUNT_BLOCK_BYTES];
    let mut total = 0;

    for (ca, cb) in a.chunks(COUNT_BLOCK_BYTES).zip(b.chunks(COUNT_BLOCK_BYTES)) {
        let out = &mut buf[..ca.len()];

        for ((o, &x), &y) in out.iter_mut().zip(ca).zip(cb) {
            *o = f(x, y);
        }

        total += bitcount_auto(out);
    }

    total
}

fn count_tail(
    a: &[u8],
    b: &[u8],
) -> usize {
    let n = a.len().min(b.len());

    bitcount_auto(if a.len() > n { &a[n..] } else { &b[n..] })
}

/// Computes bytes `offset..offset + dst.len()` of the folded result.
fn fill_range(
    dst: &mut [u8],
    offset: usize,
    inputs: &[&[u8]],
    fold: Fold,
) {
    let first = inputs[0];
    let avail = first.len().saturating_sub(offset).min(dst.len());

    if avail > 0 {
        dst[..avail].copy_from_slice(&first[offset..offset + avail]);
    }

    dst[avail..].fill(0);

    for other in &inputs[1..] {
        combine(dst, other.get(offset..).unwrap_or(&[]), fold);
    }
}

/// Inverts bytes `offset..offset + dst.len()` of `src`.
fn not_range(
    dst: &mut [u8],
    offset: usize,
    src: &[u8],
) {
    let window = src.get(offset..).unwrap_or(&[]);

    for (d, s) in dst.iter_mut().zip(window) {
        *d = !*s;
    }
}

fn bitop_impl(
    op: BitOp,
    inputs: &[&Bitmap],
    mode: LengthMode,
    parallel: bool,
) -> Result<(Bitmap, bool), OpsError> {
    let slices: Vec<&[u8]> = inputs.iter().map(|b| b.bytes.as_slice()).collect();
    let len = plan(op, &slices, mode)?;
    let mut bytes = vec![0u8; len];
    let used_parallel = run(&mut bytes, op, &slices, parallel);

    Ok((
        Bitmap {
            bytes,
            strategy: None,
        },
        used_parallel,
    ))
}

/// Validates the request and returns the result length in bytes.
fn plan(
    op: BitOp,
    inputs: &[&[u8]],
    mode: LengthMode,
) -> Result<usize, OpsError> {
    if inputs.is_empty() {
        return Err(OpsError::NoInputs);
    }
    if op == BitOp::Not && inputs.len() != 1 {
        return Err(OpsError::NotRequiresOneInput {
            inputs: inputs.len(),
        });
    }

    let longest = inputs.iter().map(|b| b.len()).max().unwrap_or(0);
    let shortest = inputs.iter().map(|b| b.len()).min().unwrap_or(0);
    let len = match (op, mode) {
        (BitOp::And, LengthMode::Native) => shortest,
        _ => longest,
    };

    if len > MAX_BITMAP_BYTES {
        return Err(OpsError::ResultTooLarge {
            requested_bytes: len,
            limit_bytes: MAX_BITMAP_BYTES,
        });
    }

    Ok(len)
}

fn fill(
    dst: &mut [u8],
    offset: usize,
    op: BitOp,
    inputs: &[&[u8]],
) {
    match op.fold() {
        Some(fold) => fill_range(dst, offset, inputs, fold),
        None => not_range(dst, offset, inputs[0]),
    }
}

/// Fills `out`; returns `true` if parallel path was taken.
fn run(
    out: &mut [u8],
    op: BitOp,
    inputs: &[&[u8]],
    parallel: bool,
) -> bool {
    #[cfg(feature = "parallel")]
    if parallel && out.len() >= PARALLEL_MIN_BYTES {
        use rayon::prelude::*;

        out.par_chunks_mut(PARALLEL_CHUNK_BYTES)
            .enumerate()
            .for_each(|(i, chunk)| fill(chunk, i * PARALLEL_CHUNK_BYTES, op, inputs));

        return true;
    }

    let _ = parallel;

    fill(out, 0, op, inputs);

    false
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Bitmap;

    fn next(state: &mut u64) -> usize {
        *state ^= *state << 13;
        *state ^= *state << 7;
        *state ^= *state << 17;
        *state as usize
    }

    fn bit(
        bytes: &[u8],
        i: usize,
    ) -> bool {
        bytes[i / 8] >> (7 - i % 8) & 1 == 1
    }

    fn random_bitmap(
        state: &mut u64,
        len: usize,
    ) -> Bitmap {
        Bitmap {
            bytes: (0..len).map(|_| next(state) as u8).collect(),
            strategy: None,
        }
    }

    fn reference_fold(
        op: BitOp,
        inputs: &[&Bitmap],
        len: usize,
    ) -> Vec<u8> {
        let mut out = vec![0u8; len];

        for i in 0..len * 8 {
            let values = inputs
                .iter()
                .map(|b| i < b.bytes.len() * 8 && bit(&b.bytes, i));
            let result = match op {
                BitOp::And => values.clone().all(|v| v),
                BitOp::Or => values.clone().any(|v| v),
                BitOp::Xor => values.clone().filter(|&v| v).count() % 2 == 1,
                BitOp::Not => !values.clone().next().unwrap(),
            };

            if result {
                out[i / 8] |= 0x80 >> (i % 8);
            }
        }

        out
    }

    fn reference_shift(
        bytes: &[u8],
        n: usize,
        pick: impl Fn(usize, usize, usize) -> Option<usize>,
    ) -> Vec<u8> {
        let bits = bytes.len() * 8;
        let mut out = vec![0u8; bytes.len()];

        for i in 0..bits {
            if let Some(src) = pick(i, n, bits) {
                if bit(bytes, src) {
                    out[i / 8] |= 0x80 >> (i % 8);
                }
            }
        }
        out
    }

    #[test]
    fn test_multi_bitop_matches_reference() {
        let mut state = 11;

        for count in 1..=5 {
            let maps: Vec<Bitmap> = (0..count)
                .map(|_| {
                    let len = 1 + next(&mut state) % 40;

                    random_bitmap(&mut state, len)
                })
                .collect();
            let refs: Vec<&Bitmap> = maps.iter().collect();
            let longest = maps.iter().map(|m| m.bytes.len()).max().unwrap();
            let shortest = maps.iter().map(|m| m.bytes.len()).min().unwrap();

            for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
                let native_len = if op == BitOp::And { shortest } else { longest };

                assert_eq!(
                    bitop(op, &refs, LengthMode::Native).unwrap().bytes,
                    reference_fold(op, &refs, native_len),
                    "{op:?} native x{count}"
                );

                assert_eq!(
                    bitop(op, &refs, LengthMode::Longest).unwrap().bytes,
                    reference_fold(op, &refs, longest),
                    "{op:?} longest x{count}"
                );
            }
        }
    }

    #[test]
    fn test_native_mode_matches_operators() {
        let mut state = 5;
        let a = random_bitmap(&mut state, 30);
        let b = random_bitmap(&mut state, 17);
        let c = random_bitmap(&mut state, 42);

        assert_eq!(
            bitop(BitOp::And, &[&a, &b, &c], LengthMode::Native)
                .unwrap()
                .bytes,
            (&(&a & &b) & &c).bytes
        );

        assert_eq!(
            bitop(BitOp::Or, &[&a, &b, &c], LengthMode::Native)
                .unwrap()
                .bytes,
            (&(&a | &b) | &c).bytes
        );
        assert_eq!(
            bitop(BitOp::Xor, &[&a, &b, &c], LengthMode::Native)
                .unwrap()
                .bytes,
            (&(&a ^ &b) ^ &c).bytes
        );
    }

    #[test]
    fn test_not_and_errors() {
        let a = Bitmap {
            bytes: vec![0b1010_0000, 0xFF],
            strategy: None,
        };

        assert_eq!(
            bitop(BitOp::Not, &[&a], LengthMode::Native).unwrap().bytes,
            vec![0b0101_1111, 0x00]
        );
        assert_eq!(
            bitop(BitOp::Not, &[&a, &a], LengthMode::Native),
            Err(OpsError::NotRequiresOneInput { inputs: 2 })
        );
        assert_eq!(
            bitop(BitOp::And, &[], LengthMode::Native),
            Err(OpsError::NoInputs)
        );
    }

    #[test]
    fn test_single_input_is_identity() {
        let mut state = 1;
        let a = random_bitmap(&mut state, 20);

        for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
            assert_eq!(bitop(op, &[&a], LengthMode::Native).unwrap(), a);
        }
    }

    #[test]
    fn test_result_size_limit_is_checked_before_allocation() {
        let big = Bitmap {
            bytes: vec![0u8; MAX_BITMAP_BYTES + 1],
            strategy: None,
        };

        assert_eq!(
            bitop(BitOp::Or, &[&big], LengthMode::Native),
            Err(OpsError::ResultTooLarge {
                requested_bytes: MAX_BITMAP_BYTES + 1,
                limit_bytes: MAX_BITMAP_BYTES
            })
        );
    }

    #[test]
    fn test_bitop_into_reuses_allocation_and_keeps_out_on_error() {
        let mut state = 3;
        let a = random_bitmap(&mut state, 100);
        let b = random_bitmap(&mut state, 60);
        let mut out = Bitmap {
            bytes: Vec::with_capacity(4096),
            strategy: None,
        };
        let ptr = out.bytes.as_ptr();

        bitop_into(&mut out, BitOp::Xor, &[&a, &b], LengthMode::Native).unwrap();

        assert_eq!(out.bytes, (&a ^ &b).bytes);
        assert_eq!(out.bytes.as_ptr(), ptr, "allocation was not reused");

        let before = out.bytes.clone();

        assert_eq!(
            bitop_into(&mut out, BitOp::Not, &[&a, &b], LengthMode::Native),
            Err(OpsError::NotRequiresOneInput { inputs: 2 })
        );
        assert_eq!(out.bytes, before);
    }

    #[test]
    fn test_in_place_matches_out_of_place() {
        let mut state = 9;
        let a_bitmap = random_bitmap(&mut state, 25);
        let b_bitmap = random_bitmap(&mut state, 40);
        let c_bitmap = random_bitmap(&mut state, 10);

        for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
            for mode in [LengthMode::Native, LengthMode::Longest] {
                let mut x = a_bitmap.clone();

                x.bitop_assign(op, &[&b_bitmap, &c_bitmap], mode).unwrap();

                assert_eq!(
                    x,
                    bitop(op, &[&a_bitmap, &b_bitmap, &c_bitmap], mode).unwrap(),
                    "{op:?} {mode:?}"
                );
            }
        }

        let mut x = a_bitmap.clone();

        x.bitop_assign(BitOp::Not, &[], LengthMode::Native).unwrap();

        assert_eq!(
            x,
            bitop(BitOp::Not, &[&a_bitmap], LengthMode::Native).unwrap()
        );

        let mut x = a_bitmap.clone();

        assert_eq!(
            x.bitop_assign(BitOp::Not, &[&b_bitmap], LengthMode::Native),
            Err(OpsError::NotRequiresOneInput { inputs: 2 })
        );
        assert_eq!(x, a_bitmap);

        let mut y = a_bitmap.clone();

        y.not_in_place();

        assert_eq!(y, (!&a_bitmap));
    }

    #[test]
    fn test_assign_operators_match_binary_operators() {
        let mut state = 4;
        let a = random_bitmap(&mut state, 33);
        let b = random_bitmap(&mut state, 12);

        let mut x = a.clone();

        x &= &b;

        assert_eq!(x, &a & &b);

        let mut x = a.clone();

        x |= &b;

        assert_eq!(x, &a | &b);

        let mut x = a.clone();

        x ^= &b;

        assert_eq!(x, &a ^ &b);

        // the other way round: the shorter one is the left operand
        let mut x = b.clone();

        x |= &a;

        assert_eq!(x, &b | &a);
    }

    #[test]
    fn test_parallel_equals_sequential_on_long_inputs() {
        let mut state = 77;
        let len = PARALLEL_MIN_BYTES + PARALLEL_CHUNK_BYTES + 12_345;
        let a = random_bitmap(&mut state, len);
        let b = random_bitmap(&mut state, len - 1_000);
        let c = random_bitmap(&mut state, len + 777);

        for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
            assert_eq!(
                bitop_parallel(op, &[&a, &b, &c], LengthMode::Native).unwrap(),
                bitop(op, &[&a, &b, &c], LengthMode::Native).unwrap(),
                "{op:?}"
            );
        }
        assert_eq!(
            bitop_parallel(BitOp::Not, &[&a], LengthMode::Native).unwrap(),
            bitop(BitOp::Not, &[&a], LengthMode::Native).unwrap()
        );
        assert_eq!(a.hamming_distance_parallel(&b), a.hamming_distance(&b));
    }

    #[test]
    fn test_shifts_and_rotations_match_reference() {
        let mut state = 21;

        for len in 1..=9 {
            let original = random_bitmap(&mut state, len);

            for n in 0..=len * 8 + 9 {
                let mut x = original.clone();

                x.shift_left(n);

                assert_eq!(
                    x.bytes,
                    reference_shift(&original.bytes, n, |i, n, bits| (i + n < bits)
                        .then_some(i + n)),
                    "shl len={len} n={n}"
                );

                let mut x = original.clone();

                x.shift_right(n);

                assert_eq!(
                    x.bytes,
                    reference_shift(&original.bytes, n, |i, n, _| (i >= n).then(|| i - n)),
                    "shr len={len} n={n}"
                );

                let mut x = original.clone();

                x.rotate_left(n);

                assert_eq!(
                    x.bytes,
                    reference_shift(&original.bytes, n, |i, n, bits| Some((i + n) % bits)),
                    "rol len={len} n={n}"
                );

                let mut x = original.clone();

                x.rotate_right(n);

                assert_eq!(
                    x.bytes,
                    reference_shift(&original.bytes, n, |i, n, bits| Some(
                        (i + bits - n % bits) % bits
                    )),
                    "ror len={len} n={n}"
                );
            }
        }
    }

    #[test]
    fn test_shift_examples_and_empty() {
        let mut x = Bitmap {
            bytes: vec![0b1000_0001, 0b0000_0001],
            strategy: None,
        };

        x.shift_left(1);

        assert_eq!(x.bytes, vec![0b0000_0010, 0b0000_0010]);

        let mut x = Bitmap {
            bytes: vec![0b1000_0001, 0b0000_0001],
            strategy: None,
        };

        x.rotate_left(1);

        assert_eq!(x.bytes, vec![0b0000_0010, 0b0000_0011]);

        let mut empty = Bitmap::new();

        empty.shift_left(5);
        empty.shift_right(5);
        empty.rotate_left(5);
        empty.rotate_right(5);

        assert_eq!(empty.bytes, [] as [u8; 0]);
    }

    #[test]
    fn test_rotation_roundtrip() {
        let mut state = 8;
        let original = random_bitmap(&mut state, 37);

        for n in [0, 1, 7, 8, 13, 100, 295, 296, 297, 10_000] {
            let mut x = original.clone();

            x.rotate_left(n);
            x.rotate_right(n);

            assert_eq!(x, original, "n={n}");
        }
    }
}
