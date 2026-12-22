//! Advanced bitwise operations for bitmaps.

use std::ops::{BitAndAssign, BitOrAssign, BitXorAssign};

use crate::{
    database::{error::OpsError, MAX_BITMAP_BYTES},
    Bitmap,
};

/// Bitmap at least this long are processed in parallel by the `parallel`
/// functions when the cargo feature in enabled.
pub const PARALLEL_MIN_BYTES: usize = 1 << 20;

/// Work unit of the parallel paths.
pub const PARALLEL_CHUNK_BYTES: usize = 256 * 1024;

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
}
