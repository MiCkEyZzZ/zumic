//! Advanced bitwise operations for bitmaps.

use std::{
    borrow::Cow,
    cell::{Cell, RefCell},
    ops::{BitAndAssign, BitOrAssign, BitXorAssign},
    rc::Rc,
    str::FromStr,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use tokio::time::Instant;

use crate::{
    database::{
        bitmap_compressed::CompressedBitmap, bitmap_error::OpsError, bitmap_simd::bitcount_auto,
        MAX_BITMAP_BYTES,
    },
    Bitmap,
};

thread_local! {
    static THREAD_OPS_ENABLED: Cell<bool> = const { Cell::new(false) };
    static THREAD_OPS_METRICS: RefCell<Option<Rc<OpsMetrics>>> = const { RefCell::new(None) };
}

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

/// Category of a recorded bit operation.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpsKind {
    /// `AND` fold (including `bitop`, `and_count`, and in-place `&=`).
    #[default]
    And,

    /// `OR` fold (including `bitop`, `or_count`, and in-place `|=`).
    Or,

    /// `XOR` fold (including `bitop` and in-place `^=`).
    Xor,

    /// `NOT` / inversion.
    Not,

    /// Hamming distance.
    Hamming,

    /// Bit shifts.
    Shift,

    /// Bit rotations.
    Rotate,

    /// Bit-pattern searches.
    Pattern,
}

/// A bit sequence to look for, most significant bit first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitPattern {
    bytes: Vec<u8>,
    bits: usize,
}

/// Iterator over the position where a pattern occurs.
#[derive(Debug, Clone)]
pub struct PatternMatches<'a> {
    bytes: &'a [u8],
    pattern: &'a BitPattern,
    cursor: usize,
    overlapping: bool,
}

/// Lock-free counters for one operation category.
#[derive(Debug, Default)]
struct OpsCounters {
    operations: AtomicU64,
    parallel_operations: AtomicU64,
    bytes_processed: AtomicU64,
    bytes_allocated: AtomicU64,
    allocations: AtomicU64,
    busy_nanos: AtomicU64,
}

/// A point-in-time copy of the counters for one [`OpsKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OpsKindSnapshot {
    /// Category of these counters.
    pub kind: OpsKind,

    /// Number of operations.
    pub operations: u64,

    /// Operations that ran on the parallel path.
    pub parallel_operations: u64,

    /// Total input bytes read.
    pub bytes_processed: u64,

    /// Total bytes of result buffers allocated.
    pub bytes_allocated: u64,

    /// Number of result buffers allocated.
    pub allocations: u64,

    /// Wall time spent in the operations, in nanoseconds.
    pub busy_nanos: u64,
}

/// A point-in-time copy of [`OpsMetrics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpsSnapshot {
    /// Number of operations across all categories.
    pub operations: u64,

    /// Operations that ran on the parallel path.
    pub parallel_operations: u64,

    /// Total input bytes read.
    pub bytes_processed: u64,

    /// Total bytes of result buffers allocated.
    pub bytes_allocated: u64,

    /// Number of result buffers allocated.
    pub allocations: u64,

    /// Wall time spent in the operations, in nanoseconds.
    pub busy_nanos: u64,

    /// Per-category counters.
    pub by_kind: [OpsKindSnapshot; 8],
}

/// Lock-free counters of bit operations, split by [`OpsKind`].
#[derive(Debug, Default)]
pub struct OpsMetrics {
    by_kind: [OpsCounters; 8],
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
        let started = begin_ops();
        let bytes_in = self.bytes.len() + others.iter().map(|b| b.bytes.len()).sum::<usize>();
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

        end_ops(
            started,
            OpsKind::from_op(op),
            bytes_in,
            self.bytes.capacity(),
            false,
        );

        Ok(())
    }

    /// Inverts every bit in place.
    pub fn not_in_place(&mut self) {
        let started = begin_ops();
        let bytes_in = self.bytes.len();

        for byte in &mut self.bytes {
            *byte = !*byte;
        }

        end_ops(started, OpsKind::Not, bytes_in, 0, false);
    }

    /// In-place form of the operators, with their length rules.
    fn assign_native(
        &mut self,
        fold: Fold,
        rhs: &Self,
    ) {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + rhs.bytes.len();
        let len = match fold {
            Fold::And => self.bytes.len().min(rhs.bytes.len()),
            Fold::Or | Fold::Xor => self.bytes.len().max(rhs.bytes.len()),
        };

        self.bytes.resize(len, 0);

        combine(&mut self.bytes, &rhs.bytes, fold);
        end_ops(started, OpsKind::from_fold(fold), bytes_in, 0, false);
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
        let started = begin_ops();
        let bytes_in = self.bytes.len() + other.bytes.len();
        let result = count_combined(&self.bytes, &other.bytes, |x, y| x ^ y, true, false);

        end_ops(started, OpsKind::Hamming, bytes_in, 0, false);

        result
    }

    /// Like [`Self::hamming_distance`], using threads for long bitmap when the
    /// `parallel` feature is enabled.
    #[must_use]
    pub fn hamming_distance_parallel(
        &self,
        other: &Self,
    ) -> usize {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + other.bytes.len();
        let result = count_combined(&self.bytes, &other.bytes, |x, y| x ^ y, true, true);

        end_ops(
            started,
            OpsKind::Hamming,
            bytes_in,
            0,
            used_parallel(self.bytes.len().min(other.bytes.len()), true),
        );

        result
    }

    /// Number of bits set in both bitmap, i.e, `bitcount` of the `AND`.
    #[must_use]
    pub fn and_count(
        &self,
        other: &Self,
    ) -> usize {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + other.bytes.len();
        let result = count_combined(&self.bytes, &other.bytes, |x, y| x & y, false, false);

        end_ops(started, OpsKind::And, bytes_in, 0, false);

        result
    }

    /// Number of bits set in at least one bitmap, i.e. `bitcount` of the `OR`.
    #[must_use]
    pub fn or_count(
        &self,
        other: &Self,
    ) -> usize {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + other.bytes.len();
        let result = count_combined(&self.bytes, &other.bytes, |x, y| x | y, true, false);

        end_ops(started, OpsKind::Or, bytes_in, 0, false);

        result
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
        let started = begin_ops();
        let bytes_in = self.bytes.len();

        shift_left_bytes(&mut self.bytes, n);
        end_ops(started, OpsKind::Shift, bytes_in, 0, false);
    }

    /// Shifts every bit `n` offsets towards the end, filling the start with
    /// zeros. Bits shifted past the end are lost; the length is unchanged.
    pub fn shift_right(
        &mut self,
        n: usize,
    ) {
        let started = begin_ops();
        let bytes_in = self.bytes.len();

        shift_right_bytes(&mut self.bytes, n);
        end_ops(started, OpsKind::Shift, bytes_in, 0, false);
    }

    /// Like [`Self::shift_left`], but the bits that fall off offset `0` wrap
    /// around to the end.
    pub fn rotate_left(
        &mut self,
        n: usize,
    ) {
        let started = begin_ops();
        let bytes_in = self.bytes.len();

        rotate_left_bytes(&mut self.bytes, n);
        end_ops(started, OpsKind::Rotate, bytes_in, 0, false);
    }

    /// Like [`Self::shift_right`], but the bits that fall off the end wrap
    /// around to offset `0`.
    pub fn rotate_right(
        &mut self,
        n: usize,
    ) {
        let started = begin_ops();
        let bytes_in = self.bytes.len();
        let bits = self.bit_len();

        if bits > 0 {
            rotate_left_bytes(&mut self.bytes, bits - n % bits);
        }

        end_ops(started, OpsKind::Rotate, bytes_in, 0, false);
    }
}

impl Bitmap {
    /// Finds the first occurrence of `pattern` inside `[start, end]`.
    #[must_use]
    pub fn find_pattern(
        &self,
        pattern: &BitPattern,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + pattern.bytes.len();
        let result = find_pattern_bytes_inner(&self.bytes, pattern, start, end);

        end_ops(started, OpsKind::Pattern, bytes_in, 0, false);

        result
    }

    /// Iterates over all occurrences of `pattern`. With `overlapping` set,
    /// occurrences may share bits; otherwise the search resumes after each
    /// match.
    #[must_use]
    pub fn find_pattern_iter<'a>(
        &'a self,
        pattern: &'a BitPattern,
        overlapping: bool,
    ) -> PatternMatches<'a> {
        end_ops(
            begin_ops(),
            OpsKind::Pattern,
            self.bytes.len() + pattern.bytes.len(),
            0,
            false,
        );
        self.find_pattern_iter_inner(pattern, overlapping)
    }

    fn find_pattern_iter_inner<'a>(
        &'a self,
        pattern: &'a BitPattern,
        overlapping: bool,
    ) -> PatternMatches<'a> {
        PatternMatches {
            bytes: &self.bytes,
            pattern,
            cursor: 0,
            overlapping,
        }
    }

    /// Counts occurrences of `pattern`; see [`Self::find_pattern_iter`].
    #[must_use]
    pub fn count_pattern(
        &self,
        pattern: &BitPattern,
        overlapping: bool,
    ) -> usize {
        let started = begin_ops();
        let bytes_in = self.bytes.len() + pattern.bytes.len();
        let result = self.find_pattern_iter_inner(pattern, overlapping).count();

        end_ops(started, OpsKind::Pattern, bytes_in, 0, false);

        result
    }
}

impl BitPattern {
    /// Uses the first `bits` bits of `bytes`.
    ///
    /// # Errors
    ///
    /// - [`OpsError::EmptyPattern`] for `bits == 0` and
    /// - [`OpsError::PatternTooLong`] if `bytes` holds fewer than `bits` bits.
    pub fn from_bytes(
        bytes: &[u8],
        bits: usize,
    ) -> Result<Self, OpsError> {
        if bits == 0 {
            return Err(OpsError::EmptyPattern);
        }
        if bits > bytes.len().saturating_mul(8) {
            return Err(OpsError::PatternTooLong {
                requested_bits: bits,
                available_bits: bytes.len().saturating_mul(8),
            });
        }

        let mut owned = bytes[..bits.div_ceil(8)].to_vec();

        let trailing = bits % 8;

        if trailing != 0 {
            let last = owned.len() - 1;

            owned[last] &= 0xFFu8 << (8 - trailing);
        }

        Ok(Self { bytes: owned, bits })
    }

    /// The low `width` bits of `value`, most significant first.
    ///
    /// # Errors
    ///
    /// - [`OpsError::InvalidPattern`] unless `1 <= width <= 64`
    pub fn from_u64(
        value: u64,
        width: u8,
    ) -> Result<Self, OpsError> {
        if width == 0 || width > 64 {
            return Err(OpsError::InvalidPattern);
        }

        let width = usize::from(width);
        let aligned = (value & mask(width)) << (64 - width);

        Self::from_bytes(&aligned.to_be_bytes(), width)
    }

    /// Number of bits in the pattern.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.bits
    }

    /// Always `false`: a pattern has at least one bit.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl CompressedBitmap {
    /// Number of bit positions where the bitmaps differ.
    #[must_use]
    pub fn hamming_distance(
        &self,
        other: &Self,
    ) -> usize {
        (self ^ other).bitcount_all()
    }
}

impl OpsCounters {
    const fn new() -> Self {
        Self {
            operations: AtomicU64::new(0),
            parallel_operations: AtomicU64::new(0),
            bytes_processed: AtomicU64::new(0),
            bytes_allocated: AtomicU64::new(0),
            allocations: AtomicU64::new(0),
            busy_nanos: AtomicU64::new(0),
        }
    }

    fn snapshot(
        &self,
        kind: OpsKind,
    ) -> OpsKindSnapshot {
        OpsKindSnapshot {
            kind,
            operations: self.operations.load(Ordering::Relaxed),
            parallel_operations: self.parallel_operations.load(Ordering::Relaxed),
            bytes_processed: self.bytes_processed.load(Ordering::Relaxed),
            bytes_allocated: self.bytes_allocated.load(Ordering::Relaxed),
            allocations: self.allocations.load(Ordering::Relaxed),
            busy_nanos: self.busy_nanos.load(Ordering::Relaxed),
        }
    }

    fn reset(&self) {
        for counter in [
            &self.operations,
            &self.parallel_operations,
            &self.bytes_processed,
            &self.bytes_allocated,
            &self.allocations,
            &self.busy_nanos,
        ] {
            counter.store(0, Ordering::Relaxed);
        }
    }

    fn record(
        &self,
        bytes_in: usize,
        bytes_out: usize,
        parallel: bool,
        elapsed: Duration,
    ) {
        self.operations.fetch_add(1, Ordering::Relaxed);
        self.bytes_processed
            .fetch_add(bytes_in as u64, Ordering::Relaxed);
        self.bytes_allocated
            .fetch_add(bytes_out as u64, Ordering::Relaxed);
        self.allocations.fetch_add(1, Ordering::Relaxed);
        self.busy_nanos
            .fetch_add(elapsed.as_nanos() as u64, Ordering::Relaxed);

        if parallel {
            self.parallel_operations.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl OpsMetrics {
    /// Creates zeroed counters.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            by_kind: [
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
                OpsCounters::new(),
            ],
        }
    }

    /// Enables recording from all bit ops on the current thread and returns a
    /// handle to its counters. Recording is off by default, so the hot path
    /// only checks a thread-local flag.
    #[must_use]
    pub fn enable_thread() -> Rc<Self> {
        let metrics = Rc::new(Self::new());

        THREAD_OPS_METRICS.with(|cell| *cell.borrow_mut() = Some(Rc::clone(&metrics)));
        THREAD_OPS_ENABLED.with(|flag| flag.set(true));

        metrics
    }

    /// Disables recording on the current thread.
    pub fn disable_thread() {
        THREAD_OPS_ENABLED.with(|flag| flag.set(false));
        THREAD_OPS_METRICS.with(|cell| *cell.borrow_mut() = None);
    }

    /// Reads all counters.
    #[must_use]
    pub fn snapshot(&self) -> OpsSnapshot {
        let mut total = OpsSnapshot {
            by_kind: std::array::from_fn(|i| self.by_kind[i].snapshot(OpsKind::ALL[i])),
            ..OpsSnapshot::default()
        };

        for kind in &total.by_kind {
            total.operations += kind.operations;
            total.parallel_operations += kind.parallel_operations;
            total.bytes_processed += kind.bytes_processed;
            total.bytes_allocated += kind.bytes_allocated;
            total.allocations += kind.allocations;
            total.busy_nanos += kind.busy_nanos;
        }

        total
    }

    /// Sets all counters back to zero.
    pub fn reset(&self) {
        for counter in &self.by_kind {
            counter.reset();
        }
    }

    fn record(
        &self,
        kind: OpsKind,
        bytes_in: usize,
        bytes_out: usize,
        parallel: bool,
        elapsed: Duration,
    ) {
        let index = match kind {
            OpsKind::And => 0,
            OpsKind::Or => 1,
            OpsKind::Xor => 2,
            OpsKind::Not => 3,
            OpsKind::Hamming => 4,
            OpsKind::Shift => 5,
            OpsKind::Rotate => 6,
            OpsKind::Pattern => 7,
        };

        self.by_kind[index].record(bytes_in, bytes_out, parallel, elapsed);
    }
}

impl OpsKind {
    /// Every recorded category.
    pub const ALL: [Self; 8] = [
        Self::And,
        Self::Or,
        Self::Xor,
        Self::Not,
        Self::Hamming,
        Self::Shift,
        Self::Rotate,
        Self::Pattern,
    ];

    const fn from_op(op: BitOp) -> Self {
        match op {
            BitOp::And => Self::And,
            BitOp::Or => Self::Or,
            BitOp::Xor => Self::Xor,
            BitOp::Not => Self::Not,
        }
    }

    const fn from_fold(fold: Fold) -> Self {
        match fold {
            Fold::And => Self::And,
            Fold::Or => Self::Or,
            Fold::Xor => Self::Xor,
        }
    }
}

impl OpsSnapshot {
    /// Counters for one operation category.
    #[must_use]
    pub fn kind(
        &self,
        kind: OpsKind,
    ) -> OpsKindSnapshot {
        self.by_kind
            .iter()
            .find(|k| k.kind == kind)
            .copied()
            .unwrap_or_default()
    }

    /// Operations per second of busy time.
    #[must_use]
    pub fn ops_per_sec(&self) -> f64 {
        ops_rate(self.operations, self.busy_nanos)
    }

    /// Input throughput in MiB per second of busy time.
    #[must_use]
    pub fn throughput_mib_per_sec(&self) -> f64 {
        throughput(self.bytes_processed, self.busy_nanos)
    }
}

impl OpsKindSnapshot {
    /// Operations per second of busy time.
    #[must_use]
    pub fn ops_per_sec(&self) -> f64 {
        ops_rate(self.operations, self.busy_nanos)
    }

    /// Input throughput in MiB per second of busy time.
    #[must_use]
    pub fn throughput_mib_per_sec(&self) -> f64 {
        throughput(self.bytes_processed, self.busy_nanos)
    }
}

impl Default for OpsSnapshot {
    fn default() -> Self {
        Self {
            operations: 0,
            parallel_operations: 0,
            bytes_processed: 0,
            bytes_allocated: 0,
            allocations: 0,
            busy_nanos: 0,
            by_kind: std::array::from_fn(|i| OpsKindSnapshot {
                kind: OpsKind::ALL[i],
                ..OpsKindSnapshot::default()
            }),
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

impl Iterator for PatternMatches<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        let at = find_pattern_bytes_inner(self.bytes, self.pattern, self.cursor, usize::MAX)?;

        self.cursor = at.saturating_add(if self.overlapping {
            1
        } else {
            self.pattern.bits
        });

        Some(at)
    }
}

impl FromStr for BitPattern {
    type Err = OpsError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut bytes = Vec::new();
        let mut bits = 0usize;

        for c in s.chars() {
            let bit = match c {
                '0' => false,
                '1' => true,
                '_' => continue,
                _ => return Err(OpsError::InvalidPattern),
            };

            if bits.is_multiple_of(8) {
                bytes.push(0u8);
            }
            if bit {
                let last = bytes.len() - 1;

                bytes[last] |= 0x80 >> (bits % 8);
            }

            bits += 1;
        }

        Self::from_bytes(&bytes, bits)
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
    let started = begin_ops();
    let bytes_in: usize = inputs.iter().map(|b| b.bytes.len()).sum();
    let (bitmap, used_parallel) = bitop_impl(op, inputs, mode, false)?;

    end_ops(
        started,
        OpsKind::from_op(op),
        bytes_in,
        bitmap.bytes.capacity(),
        used_parallel,
    );

    Ok(bitmap)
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
    let started = begin_ops();
    let bytes_in: usize = inputs.iter().map(|b| b.bytes.len()).sum();
    let (bitmap, used_parallel) = bitop_impl(op, inputs, mode, true)?;

    end_ops(
        started,
        OpsKind::from_op(op),
        bytes_in,
        bitmap.bytes.capacity(),
        used_parallel,
    );

    Ok(bitmap)
}

/// Like [`bitop`], but writes into `out` and reuses its allocation. `out` is
/// left untouched on error. Inputs whose buffer overlaps `out` (for example
/// when `out` is also passed as an input via a raw pointer) are snapshotted
/// before `out` is resized.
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
    let started = begin_ops();
    let bytes_in: usize = inputs.iter().map(|b| b.bytes.len()).sum();
    let copies: Vec<Cow<'_, [u8]>> = inputs
        .iter()
        .map(|b| {
            if buffers_overlap(&out.bytes, &b.bytes) {
                Cow::Owned(b.bytes.clone())
            } else {
                Cow::Borrowed(b.bytes.as_slice())
            }
        })
        .collect();
    let slices: Vec<&[u8]> = copies.iter().map(Cow::as_ref).collect();
    let len = plan(op, &slices, mode)?;

    out.bytes.clear();
    out.bytes.resize(len, 0);

    let used_parallel = run(&mut out.bytes, op, &slices, false);

    end_ops(
        started,
        OpsKind::from_op(op),
        bytes_in,
        out.bytes.capacity(),
        used_parallel,
    );

    Ok(())
}

/// Like [`bitop`] or [`bitop_parallel`], and records the call in `metrics`.
///
/// # Errors
///
/// Same as [`bitop`].
pub fn bitop_metered(
    metrics: &OpsMetrics,
    op: BitOp,
    inputs: &[&Bitmap],
    mode: LengthMode,
    parallel: bool,
) -> Result<Bitmap, OpsError> {
    let global_started = begin_ops();
    let started = Instant::now();
    let bytes_in: usize = inputs.iter().map(|b| b.bytes.len()).sum();
    let (bitmap, used_parallel) = bitop_impl(op, inputs, mode, parallel)?;
    let kind = OpsKind::from_op(op);
    let bytes_out = bitmap.bytes.capacity();

    metrics.record(kind, bytes_in, bytes_out, used_parallel, started.elapsed());
    end_ops(global_started, kind, bytes_in, bytes_out, used_parallel);

    Ok(bitmap)
}

/// Finds the first occurrence of `pattern` that lies entirely inside `[start,
/// end]`. `end` is clamped to the length of `bytes`.
#[must_use]
pub fn find_pattern_bytes(
    bytes: &[u8],
    pattern: &BitPattern,
    start: usize,
    end: usize,
) -> Option<usize> {
    let started = begin_ops();
    let result = find_pattern_bytes_inner(bytes, pattern, start, end);

    end_ops(
        started,
        OpsKind::Pattern,
        bytes.len() + pattern.bytes.len(),
        0,
        false,
    );

    result
}

/// Whether a long operation took the parallel path.
#[inline]
const fn used_parallel(
    len: usize,
    requested: bool,
) -> bool {
    requested && cfg!(feature = "parallel") && len >= PARALLEL_MIN_BYTES
}

fn ops_rate(
    operations: u64,
    busy_nanos: u64,
) -> f64 {
    if busy_nanos == 0 {
        return 0.0;
    }

    operations as f64 / (busy_nanos as f64 / 1e9)
}

fn throughput(
    bytes: u64,
    busy_nanos: u64,
) -> f64 {
    if busy_nanos == 0 {
        return 0.0;
    }

    bytes as f64 / (1024.0 * 1024.0) / (busy_nanos as f64 / 1e9)
}

/// Starts timing an operation only when metrics are enabled on this thread.
#[inline]
fn begin_ops() -> Option<(Rc<OpsMetrics>, Instant)> {
    if !THREAD_OPS_ENABLED.with(Cell::get) {
        return None;
    }

    let metrics = THREAD_OPS_METRICS.with(|cell| cell.borrow().as_ref().cloned())?;

    Some((metrics, Instant::now()))
}

/// Records an operation in this thread's collector when enabled.
#[inline]
fn end_ops(
    started: Option<(Rc<OpsMetrics>, Instant)>,
    kind: OpsKind,
    bytes_in: usize,
    bytes_out: usize,
    parallel: bool,
) {
    if let Some((metrics, started)) = started {
        metrics.record(kind, bytes_in, bytes_out, parallel, started.elapsed());
    }
}

fn find_pattern_bytes_inner(
    bytes: &[u8],
    pattern: &BitPattern,
    start: usize,
    end: usize,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));
    let m = pattern.bits;

    if end < m || start > end {
        return None;
    }

    let last_start = end - m;
    let k = m.min(56);
    let prefix = read_bits(&pattern.bytes, 0, k);

    for b in start / 8..=last_start / 8 {
        let window = load_be8(bytes, b);

        for s in 0..8 {
            let p = b * 8 + s;

            if p < start {
                continue;
            }
            if p > last_start {
                break;
            }
            if (window >> (64 - k - s)) & mask(k) == prefix
                && (m == k || rest_matches(bytes, pattern, p, k))
            {
                return Some(p);
            }
        }
    }

    None
}

const fn mask(width: usize) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

/// True if two non-empty byte buffers share any address.
fn buffers_overlap(
    a: &[u8],
    b: &[u8],
) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }

    let start_a = a.as_ptr() as usize;
    let start_b = b.as_ptr() as usize;

    start_a < start_b.saturating_add(b.len()) && start_b < start_a.saturating_add(a.len())
}

fn rest_matches(
    bytes: &[u8],
    pattern: &BitPattern,
    at: usize,
    from: usize,
) -> bool {
    let mut done = from;

    while done < pattern.bits {
        let width = (pattern.bits - done).min(64);

        if read_bits(bytes, at + done, width) != read_bits(&pattern.bytes, done, width) {
            return false;
        }

        done += width;
    }

    true
}

fn read_bits(
    bytes: &[u8],
    offset: usize,
    width: usize,
) -> u64 {
    let first = offset / 8;
    let last = (offset + width - 1) / 8;
    let mut acc = 0u128;

    for i in first..=last {
        acc = (acc << 8) | u128::from(bytes.get(i).copied().unwrap_or(0));
    }

    let shift = (last - first + 1) * 8 - offset % 8 - width;

    ((acc >> shift) as u64) & mask(width)
}

fn load_be8(
    bytes: &[u8],
    at: usize,
) -> u64 {
    let mut chunk = [0u8; 8];
    let avail = bytes.len().saturating_sub(at).min(8);

    if avail > 0 {
        chunk[..avail].copy_from_slice(&bytes[at..at + avail]);
    }

    u64::from_be_bytes(chunk)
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

    fn naive_find(
        haystack: &[u8],
        pattern: &[bool],
        start: usize,
        end: usize,
    ) -> Option<usize> {
        let end = end.min(haystack.len() * 8);
        let m = pattern.len();

        if end < m || start > end - m {
            return None;
        }

        (start..=end - m).find(|&p| (0..m).all(|j| bit(haystack, p + j) == pattern[j]))
    }

    fn patterned(
        seed: u64,
        len: usize,
    ) -> Vec<u8> {
        let mut state = seed;
        let mut bytes = Vec::with_capacity(len);

        while bytes.len() < len {
            let run = 1 + next(&mut state) % 40;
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

    fn bits_to_bytes(bits: &[bool]) -> Vec<u8> {
        let mut out = vec![0u8; bits.len().div_ceil(8)];

        for (i, &b) in bits.iter().enumerate() {
            if b {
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
    fn test_bitop_into_handles_aliased_input() {
        // Safe Rust prevents passing `&mut a` and `&a` to the same call; a raw
        // pointer models the aliasing an unsafe/FFI caller can produce.
        let mut state = 17;
        let b = random_bitmap(&mut state, 25);

        for op in [BitOp::And, BitOp::Or, BitOp::Xor, BitOp::Not] {
            for mode in [LengthMode::Native, LengthMode::Longest] {
                let mut a = random_bitmap(&mut state, 40);
                let original = a.clone();
                let ptr = std::ptr::from_ref(&a);
                // SAFETY: `ptr` points to a live `Bitmap`; `bitop_into` snapshots
                // overlapping inputs before resizing `out`.
                let alias: &Bitmap = unsafe { &*ptr };
                let aliased_inputs: Vec<&Bitmap> = if op == BitOp::Not {
                    vec![alias]
                } else {
                    vec![alias, &b]
                };
                let expected_inputs: Vec<&Bitmap> = if op == BitOp::Not {
                    vec![&original]
                } else {
                    vec![&original, &b]
                };
                let expected = bitop(op, &expected_inputs, mode).unwrap();

                bitop_into(&mut a, op, &aliased_inputs, mode).unwrap();

                assert_eq!(a, expected, "{op:?} {mode:?}");
            }
        }

        // An error must leave an aliased `out` untouched.
        let mut a = random_bitmap(&mut state, 40);
        let before = a.clone();
        let ptr = std::ptr::from_ref(&a);
        // SAFETY: `ptr` points to a live `Bitmap` and is not dereferenced after `a`
        // changes.
        let alias: &Bitmap = unsafe { &*ptr };

        assert_eq!(
            bitop_into(&mut a, BitOp::Not, &[alias, &b], LengthMode::Native),
            Err(OpsError::NotRequiresOneInput { inputs: 2 })
        );
        assert_eq!(a, before);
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

    #[test]
    fn test_find_pattern_matches_naive() {
        let mut state = 31;

        for seed in 1..=3 {
            let haystack = patterned(seed, 200);
            let bm = Bitmap {
                bytes: haystack.clone(),
                strategy: None,
            };

            for m in [1usize, 2, 7, 8, 9, 31, 55, 56, 57, 63, 64, 65, 70, 130] {
                for round in 0..40 {
                    // Half of the patterns are cut from the haystack, so they
                    // really occur.
                    let pattern: Vec<bool> = if round % 2 == 0 {
                        let at = next(&mut state) % (haystack.len() * 8 - m);

                        (0..m).map(|j| bit(&haystack, at + j)).collect()
                    } else {
                        (0..m).map(|_| next(&mut state).is_multiple_of(2)).collect()
                    };
                    let pat = BitPattern::from_bytes(&bits_to_bytes(&pattern), m).unwrap();
                    let start = next(&mut state) % (haystack.len() * 8 + 20);
                    let end = start + next(&mut state) % (haystack.len() * 8);

                    assert_eq!(
                        bm.find_pattern(&pat, start, end),
                        naive_find(&haystack, &pattern, start, end),
                        "m={m} start={start} end={end}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_pattern_iteration_overlapping_and_not() {
        // 1111 contains 11 three times overlapping and twice without overlap
        let bm = Bitmap {
            bytes: vec![0b1111_0000],
            strategy: None,
        };
        let pat: BitPattern = "11".parse().unwrap();

        assert_eq!(
            bm.find_pattern_iter(&pat, true).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        assert_eq!(
            bm.find_pattern_iter(&pat, false).collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert_eq!(bm.count_pattern(&pat, true), 3);
        assert_eq!(bm.count_pattern(&pat, false), 2);

        let none: BitPattern = "101".parse().unwrap();

        assert_eq!(bm.count_pattern(&none, true), 0);
    }

    #[test]
    fn test_pattern_across_byte_boundary_and_range_limits() {
        let bm = Bitmap {
            bytes: vec![0b0000_0001, 0b1000_0000],
            strategy: None,
        };
        let pat: BitPattern = "11".parse().unwrap();

        assert_eq!(bm.find_pattern(&pat, 0, 16), Some(7));
        // the occurrence must lie entirely inside the range
        assert_eq!(bm.find_pattern(&pat, 0, 8), None);
        assert_eq!(bm.find_pattern(&pat, 8, 16), None);
        assert_eq!(bm.find_pattern(&pat, 7, 9), Some(7));
        assert_eq!(bm.find_pattern(&pat, 0, usize::MAX), Some(7));
    }

    #[test]
    fn test_pattern_constructors() {
        assert_eq!(
            "1010_0001".parse::<BitPattern>().unwrap(),
            BitPattern::from_bytes(&[0b1010_0001], 8).unwrap()
        );
        assert_eq!(
            BitPattern::from_u64(0b101, 3).unwrap(),
            "101".parse().unwrap()
        );
        assert_eq!(BitPattern::from_u64(u64::MAX, 64).unwrap().len(), 64);
        // unused trailing bits do not matter
        assert_eq!(
            BitPattern::from_bytes(&[0b1011_1111], 3).unwrap(),
            BitPattern::from_bytes(&[0b1010_0000], 3).unwrap()
        );
        assert_eq!("".parse::<BitPattern>(), Err(OpsError::EmptyPattern));
        assert_eq!("10x1".parse::<BitPattern>(), Err(OpsError::InvalidPattern));
        assert_eq!(
            BitPattern::from_bytes(&[0], 9),
            Err(OpsError::PatternTooLong {
                requested_bits: 9,
                available_bits: 8
            })
        );
        assert_eq!(BitPattern::from_u64(1, 0), Err(OpsError::InvalidPattern));
        assert_eq!(BitPattern::from_u64(1, 65), Err(OpsError::InvalidPattern));
    }

    #[test]
    fn test_hamming_and_counts_match_materialized_results() {
        let mut state = 13;

        for (la, lb) in [
            (0, 0),
            (10, 10),
            (10, 3),
            (3, 10),
            (5000, 4096),
            (9000, 9000),
        ] {
            let a = random_bitmap(&mut state, la);
            let b = random_bitmap(&mut state, lb);

            assert_eq!(
                a.hamming_distance(&b),
                (&a ^ &b).bitcount_all(),
                "{la}/{lb}"
            );
            assert_eq!(a.and_count(&b), (&a & &b).bitcount_all(), "{la}/{lb}");
            assert_eq!(a.or_count(&b), (&a | &b).bitcount_all(), "{la}/{lb}");
            assert_eq!(a.hamming_distance(&b), b.hamming_distance(&a));
        }

        let a = random_bitmap(&mut state, 100);

        assert_eq!(a.hamming_distance(&a), 0);
    }

    #[test]
    fn test_compressed_hamming_matches_dense() {
        let a = Bitmap {
            bytes: patterned(1, 30_000),
            strategy: None,
        };
        let b = Bitmap {
            bytes: patterned(2, 21_000),
            strategy: None,
        };

        assert_eq!(
            CompressedBitmap::from(&a).hamming_distance(&CompressedBitmap::from(&b)),
            a.hamming_distance(&b)
        );
    }

    #[test]
    fn test_metrics_count_operations_and_allocations() {
        let metrics = OpsMetrics::new();
        let mut state = 2;
        let a = random_bitmap(&mut state, 1000);
        let b = random_bitmap(&mut state, 600);

        assert_eq!(metrics.snapshot(), OpsSnapshot::default());

        let out = bitop_metered(&metrics, BitOp::Or, &[&a, &b], LengthMode::Native, false).unwrap();
        let snap = metrics.snapshot();

        assert_eq!(snap.operations, 1);
        assert_eq!(snap.allocations, 1);
        assert_eq!(snap.bytes_processed, 1600);
        assert_eq!(snap.bytes_allocated, out.bytes.capacity() as u64);
        assert_eq!(snap.parallel_operations, 0);
        assert_eq!(snap.kind(OpsKind::Or).operations, 1);
        assert_eq!(snap.kind(OpsKind::And).operations, 0);
        assert_eq!(
            snap.by_kind.iter().map(|k| k.operations).sum::<u64>(),
            snap.operations
        );

        // a failed call records nothing
        assert!(bitop_metered(&metrics, BitOp::Not, &[&a, &b], LengthMode::Native, false).is_err());
        assert_eq!(metrics.snapshot().operations, 1);

        metrics.reset();

        assert_eq!(metrics.snapshot(), OpsSnapshot::default());
        assert!(OpsSnapshot::default().throughput_mib_per_sec().abs() < f64::EPSILON);
        assert!(OpsKindSnapshot::default().ops_per_sec().abs() < f64::EPSILON);
    }

    #[test]
    fn test_thread_metrics_split_by_operation_kind() {
        let metrics = OpsMetrics::enable_thread();
        let mut state = 77;
        let a = random_bitmap(&mut state, 32);
        let b = random_bitmap(&mut state, 24);
        let pat: BitPattern = "101".parse().unwrap();

        bitop(BitOp::And, &[&a, &b], LengthMode::Native).unwrap();
        let mut out = a.clone();

        bitop_into(&mut out, BitOp::Xor, &[&a, &b], LengthMode::Native).unwrap();
        out.not_in_place();
        let _ = a.hamming_distance(&b);
        let _ = a.and_count(&b);
        let _ = a.or_count(&b);
        out.shift_left(1);
        out.rotate_right(1);
        let _ = a.find_pattern(&pat, 0, usize::MAX);
        let _ = a.count_pattern(&pat, true);
        let _ = find_pattern_bytes(&a.bytes, &pat, 0, usize::MAX);

        assert_eq!(
            a.find_pattern_iter(&pat, false).count(),
            a.count_pattern(&pat, false)
        );

        let snap = metrics.snapshot();

        OpsMetrics::disable_thread();

        assert_eq!(snap.kind(OpsKind::And).operations, 2);
        assert_eq!(snap.kind(OpsKind::Or).operations, 1);
        assert_eq!(snap.kind(OpsKind::Xor).operations, 1);
        assert_eq!(snap.kind(OpsKind::Not).operations, 1);
        assert_eq!(snap.kind(OpsKind::Hamming).operations, 1);
        assert_eq!(snap.kind(OpsKind::Shift).operations, 1);
        assert_eq!(snap.kind(OpsKind::Rotate).operations, 1);
        assert_eq!(snap.kind(OpsKind::Pattern).operations, 5);
        assert_eq!(snap.operations, 13);
        assert_eq!(
            snap.by_kind.iter().map(|k| k.operations).sum::<u64>(),
            snap.operations
        );
        assert!(snap.kind(OpsKind::And).busy_nanos > 0);
        assert!(snap.ops_per_sec() > 0.0);
        assert!(snap.kind(OpsKind::And).ops_per_sec() > 0.0);
        assert!(snap.bytes_processed > 0);
    }

    #[test]
    fn test_thread_metrics_disabled_records_nothing() {
        let metrics = OpsMetrics::enable_thread();
        let a = Bitmap {
            bytes: vec![0b1010_1010],
            strategy: None,
        };

        OpsMetrics::disable_thread();
        bitop(BitOp::And, &[&a], LengthMode::Native).unwrap();
        assert_eq!(metrics.snapshot(), OpsSnapshot::default());

        // Enabling again installs a fresh, zeroed collector.
        let fresh = OpsMetrics::enable_thread();
        assert_eq!(fresh.snapshot(), OpsSnapshot::default());
        OpsMetrics::disable_thread();
    }
}
