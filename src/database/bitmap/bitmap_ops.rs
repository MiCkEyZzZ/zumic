//! Advanced bitwise operations for bitmaps.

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
}
