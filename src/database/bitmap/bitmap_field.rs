//! Bit field operations (BITFIELD) for dense and compressed bitmap.

use std::str::FromStr;

use crate::{
    database::{
        bitmap_common::MAX_BITMAP_BYTES,
        bitmap_compressed::{AdaptiveBitmap, CompressedBitmap, Repr},
        bitmap_error::FieldError,
    },
    Bitmap,
};

macro_rules! impl_field_methods {
    ($t:ty) => {
        impl $t {
            /// Reads a field; see [`get_field`].
            ///
            /// # Errors
            ///
            /// - [`FieldError`]
            pub fn get_field(
                &self,
                offset: usize,
                ty: FieldType,
                opts: FieldOptions,
            ) -> Result<i128, FieldError> {
                get_field(self, offset, ty, opts)
            }

            /// Writes a field and returns the old value; see [`set_field`].
            ///
            /// # Errors
            ///
            /// - [`FieldError`]
            pub fn set_field(
                &mut self,
                offset: usize,
                ty: FieldType,
                value: i128,
                overflow: Overflow,
                opts: FieldOptions,
            ) -> Result<i128, FieldError> {
                set_field(self, offset, ty, value, overflow, opts)
            }

            /// Adds to a field and returns the new value; see [`incr_field`].
            ///
            /// # Errors
            ///
            /// See [`FieldError`].
            pub fn incr_field(
                &mut self,
                offset: usize,
                ty: FieldType,
                delta: i128,
                overflow: Overflow,
                opts: FieldOptions,
            ) -> Result<i128, FieldError> {
                incr_field(self, offset, ty, delta, overflow, opts)
            }

            /// Subtracts from a field and returns the new value; see [`decr_field`].
            ///
            /// # Errors
            ///
            /// See [`FieldError`].
            pub fn decr_field(
                &mut self,
                offset: usize,
                ty: FieldType,
                delta: i128,
                overflow: Overflow,
                opts: FieldOptions,
            ) -> Result<i128, FieldError> {
                decr_field(self, offset, ty, delta, overflow, opts)
            }

            /// Runs a `BITFIELD` command; see [`bitfield`].
            ///
            /// # Errors
            ///
            /// - [`FieldError`].
            pub fn bitfield(
                &mut self,
                ops: &[FieldOp],
                opts: FieldOptions,
            ) -> Result<Vec<Option<i128>>, FieldError> {
                bitfield(self, ops, opts)
            }
        }
    };
}

/// Byte-window access that field operations are built on.
pub trait FieldStore {
    /// Reads `out.len()` bytes starting at `byte`; bytes past the end read as
    /// zero and the store is not modified.
    fn read_window(
        &self,
        byte: usize,
        out: &mut [u8],
    );

    /// Writes `data` starting at `byte`, growing the store to cover it.
    ///
    /// # Errors
    ///
    /// - [`FieldError::BitmapTooLarge`] when the write would grow past the
    ///   bitmap size limit.
    fn write_window(
        &mut self,
        byte: usize,
        data: &[u8],
    ) -> Result<(), FieldError>;
}

/// Bit-level access used by stores that cannot be patched byte-wise.
pub trait BitIo {
    /// Returns the bit value at `offset`.
    fn bit(
        &self,
        offset: usize,
    ) -> bool;

    /// Sets the bit at `offset` to `value`.
    fn put(
        &mut self,
        offset: usize,
        value: bool,
    );

    /// Returns the logical length in bytes.
    fn byte_len(&self) -> usize;
}

/// A field may reach past this many bits.
pub const MAX_FIELD_END_BITS: u64 = 1 << 32;

/// Bit layout of the field value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Endianness {
    /// Most significant bit at the lowest offset
    #[default]
    Big,

    /// Least significant 8-bit group at the lowest offset
    Little,
}

/// Offset restriction, so slow unaligned accesses can be rejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Alignment {
    /// Any bit offset
    #[default]
    Any,

    /// `offset % width == 0`
    Slot,

    /// `offset % 8 == 0`, which also enables the whole-byte fast path
    Byte,
}

/// How a result that does not fit the field is handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Overflow {
    /// Wrap around modulo `2^width` (Redis default).
    #[default]
    Wrap,

    /// Clamp to the nearest bound of the type.
    Sat,

    /// Leave the field untouched and report [`FieldError::Overflow`].
    Fail,
}

/// Field position: a bit offset, or a slot index `#N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldOffset {
    /// Absolute bit offset
    Bit(usize),

    /// `n * width` bits.
    Slot(usize),
}

/// One step of a [`bitfield`] command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldOp {
    /// Reads a field
    Get {
        /// Field type
        ty: FieldType,

        /// Field type
        offset: FieldOffset,
    },

    /// Writes a field and returns the old value
    Set {
        /// Field type
        ty: FieldType,

        /// Field position
        offset: FieldOffset,

        /// New value
        value: i128,
    },

    /// Adds `delta` (negative for decrement) and returns the new value
    IncrBy {
        /// Field type
        ty: FieldType,

        /// Field position
        offset: FieldOffset,

        /// Signed increment
        delta: i128,
    },

    /// Sets the overflow mode of the following `Set` and `IncrBy` steps
    Overflow(Overflow),
}

/// Integer type of a field: signedness and width in bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FieldType {
    signed: bool,
    width: u8,
}

/// Options shared by field operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FieldOptions {
    /// Bit layout of the value
    pub endian: Endianness,

    /// Offset restriction
    pub alignment: Alignment,
}

impl FieldType {
    /// Unsigned 8-bit.
    pub const U8: Self = Self {
        signed: false,
        width: 8,
    };

    /// Signed 8-bit.
    pub const I8: Self = Self {
        signed: true,
        width: 8,
    };

    /// Unsigned 16-bit.
    pub const U16: Self = Self {
        signed: false,
        width: 16,
    };

    /// Signed 16-bit.
    pub const I16: Self = Self {
        signed: true,
        width: 16,
    };

    /// Unsigned 32-bit.
    pub const U32: Self = Self {
        signed: false,
        width: 32,
    };

    /// Signed 32-bit.
    pub const I32: Self = Self {
        signed: true,
        width: 32,
    };

    /// Unsigned 64-bit.
    pub const U64: Self = Self {
        signed: false,
        width: 64,
    };

    /// Signed 64-bit.
    pub const I64: Self = Self {
        signed: true,
        width: 64,
    };

    /// Creates a type; the width must be in `1..=64`.
    ///
    /// # Errors
    ///
    /// - [`FieldError::InvalidWidth`] for other widths.
    pub const fn new(
        signed: bool,
        width: u8,
    ) -> Result<Self, FieldError> {
        if width == 0 || width > 64 {
            Err(FieldError::InvalidWidth(width))
        } else {
            Ok(Self { signed, width })
        }
    }

    /// Width in bits.
    #[must_use]
    pub const fn width(self) -> u8 {
        self.width
    }

    /// Whether the type is signed.
    #[must_use]
    pub const fn is_signed(self) -> bool {
        self.signed
    }

    /// Smallest representable value.
    #[must_use]
    pub const fn min(self) -> i128 {
        if self.signed {
            -(1i128 << (self.width - 1))
        } else {
            0
        }
    }

    /// Largest representable value.
    #[must_use]
    pub const fn max(self) -> i128 {
        if self.signed {
            (1i128 << (self.width - 1)) - 1
        } else {
            (1i128 << self.width) - 1
        }
    }
}

impl FieldOffset {
    /// Resolves to an absolute bit offset for a field of `width` bits.
    ///
    /// # Errors
    ///
    /// - [`FieldError::OffsetOutOfRange`]
    pub fn resolve(
        self,
        width: u8,
    ) -> Result<usize, FieldError> {
        match self {
            Self::Bit(bit) => Ok(bit),
            Self::Slot(n) => n
                .checked_mul(usize::from(width))
                .ok_or(FieldError::OffsetOutOfRange),
        }
    }
}

impl FromStr for FieldType {
    type Err = FieldError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut chars = s.chars();
        let signed = match chars.next() {
            Some('i' | 'I') => true,
            Some('u' | 'U') => false,
            _ => return Err(FieldError::InvalidType),
        };
        let width: u8 = chars
            .as_str()
            .parse()
            .map_err(|_| FieldError::InvalidType)?;

        Self::new(signed, width)
    }
}

impl FieldStore for Bitmap {
    fn read_window(
        &self,
        byte: usize,
        out: &mut [u8],
    ) {
        out.fill(0);

        if byte < self.bytes.len() {
            let n = out.len().min(self.bytes.len() - byte);

            out[..n].copy_from_slice(&self.bytes[byte..byte + n]);
        }
    }

    fn write_window(
        &mut self,
        byte: usize,
        data: &[u8],
    ) -> Result<(), FieldError> {
        let end = byte + data.len();

        if end > self.bytes.len() && end > MAX_BITMAP_BYTES {
            return Err(FieldError::BitmapTooLarge {
                requested_bytes: end,
                limit_bytes: MAX_BITMAP_BYTES,
            });
        }

        if end > self.bytes.len() {
            self.bytes.resize(end, 0);
        }

        self.bytes[byte..end].copy_from_slice(data);

        Ok(())
    }
}

impl FieldStore for CompressedBitmap {
    fn read_window(
        &self,
        byte: usize,
        out: &mut [u8],
    ) {
        self.read_bytes(byte, out);
    }

    fn write_window(
        &mut self,
        byte: usize,
        data: &[u8],
    ) -> Result<(), FieldError> {
        write_bits_diff(self, byte, data)
    }
}

impl BitIo for CompressedBitmap {
    fn bit(
        &self,
        offset: usize,
    ) -> bool {
        self.get_bit(offset)
    }

    fn put(
        &mut self,
        offset: usize,
        value: bool,
    ) {
        self.set_bit(offset, value);
    }

    fn byte_len(&self) -> usize {
        self.byte_len()
    }
}

impl FieldStore for AdaptiveBitmap {
    fn read_window(
        &self,
        byte: usize,
        out: &mut [u8],
    ) {
        match &self.repr {
            Repr::Dense(dense) => dense.read_window(byte, out),
            Repr::Compressed(packed) => packed.read_bytes(byte, out),
        }
    }

    fn write_window(
        &mut self,
        byte: usize,
        data: &[u8],
    ) -> Result<(), FieldError> {
        write_bits_diff(self, byte, data)
    }
}

impl BitIo for AdaptiveBitmap {
    fn bit(
        &self,
        offset: usize,
    ) -> bool {
        self.get_bit(offset)
    }

    fn put(
        &mut self,
        offset: usize,
        value: bool,
    ) {
        self.set_bit(offset, value);
    }

    fn byte_len(&self) -> usize {
        match &self.repr {
            Repr::Dense(dense) => dense.bytes.len(),
            Repr::Compressed(packed) => packed.byte_len(),
        }
    }
}

/// Reads a field. Bits past the end of the bitmap read as zero and the bitmap
/// is not grow.
///
/// # Errors
///
/// - Range or alignment errors; see [`FieldError`]
pub fn get_field<S: FieldStore + ?Sized>(
    store: &S,
    offset: usize,
    ty: FieldType,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    validate(offset, ty, opts)?;

    Ok(get_inner(store, offset, ty, opts))
}

/// Writes a field and returns the previous value. The bitmap grows to cover the
/// field.
///
/// # Errors
///
/// - [`FieldError::Overflow`]
/// - [`Overflow::Fail`]
pub fn set_field<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    value: i128,
    overflow: Overflow,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    validate(offset, ty, opts)?;
    set_inner(store, offset, ty, value, overflow, opts)
}

/// Adds `delta` to a field and returns the new value. A negative `delta` is a
/// decrement.
///
/// # Errors
///
/// Same as [`set_field`]; nothing is written on error.
pub fn incr_field<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    delta: i128,
    overflow: Overflow,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    validate(offset, ty, opts)?;
    incr_inner(store, offset, ty, delta, overflow, opts)
}

/// Subtracts [`incr_field`].
///
/// # Errors
///
/// - [`incr_field`].
pub fn decr_field<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    delta: i128,
    overflow: Overflow,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    // -i128::MIN does not exist, so negate with saturation.
    incr_field(store, offset, ty, delta.saturating_neg(), overflow, opts)
}

/// Runs a `BITFIELD` command.
///
/// # Errors
///
/// - Range or alignment errors of any step.
pub fn bitfield<S: FieldStore + ?Sized>(
    store: &mut S,
    ops: &[FieldOp],
    opts: FieldOptions,
) -> Result<Vec<Option<i128>>, FieldError> {
    for op in ops {
        match *op {
            FieldOp::Get { ty, offset }
            | FieldOp::Set { ty, offset, .. }
            | FieldOp::IncrBy { ty, offset, .. } => {
                validate(offset.resolve(ty.width)?, ty, opts)?;
            }
            FieldOp::Overflow(_) => {}
        }
    }

    let mut mode = Overflow::Wrap;
    let mut replies = Vec::new();

    for op in ops {
        let reply = match *op {
            FieldOp::Overflow(next) => {
                mode = next;
                continue;
            }
            FieldOp::Get { ty, offset } => {
                Ok(get_inner(store, offset.resolve(ty.width)?, ty, opts))
            }
            FieldOp::Set { ty, offset, value } => {
                set_inner(store, offset.resolve(ty.width)?, ty, value, mode, opts)
            }
            FieldOp::IncrBy { ty, offset, delta } => {
                incr_inner(store, offset.resolve(ty.width)?, ty, delta, mode, opts)
            }
        };

        replies.push(match reply {
            Ok(value) => Some(value),
            Err(FieldError::Overflow) => None,
            Err(e) => return Err(e),
        });
    }

    Ok(replies)
}

const fn mask(width: u32) -> u64 {
    if width >= 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

/// Interprets `raw` as a field value, sign-extending signed types.
const fn decode(
    raw: u64,
    ty: FieldType,
) -> i128 {
    if ty.signed {
        let shift = 128 - ty.width as u32;

        ((raw as i128) << shift) >> shift
    } else {
        raw as i128
    }
}

/// Two's complement bits of `value`, truncated to the field width.
const fn encode(
    value: i128,
    ty: FieldType,
) -> u64 {
    let bytes = value.to_le_bytes();

    let raw = u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]);

    raw & mask(ty.width as u32)
}

/// Writes only the bits that changed, then touches the last bit so the logical
/// length covers the window, exactly like the dense `resize`. Going through
/// `set_bit` keeps the adaptive switching and the container rebalancing.
fn write_bits_diff<S: BitIo>(
    store: &mut S,
    byte: usize,
    data: &[u8],
) -> Result<(), FieldError> {
    let end = byte + data.len();

    if end > store.byte_len() && end > MAX_BITMAP_BYTES {
        return Err(FieldError::BitmapTooLarge {
            requested_bytes: end,
            limit_bytes: MAX_BITMAP_BYTES,
        });
    }

    let base = byte * 8;

    for (i, &b) in data.iter().enumerate() {
        for k in 0..8 {
            let new = (b >> (7 - k)) & 1 == 1;
            let pos = base + i * 8 + k;

            if store.bit(pos) != new {
                store.put(pos, new);
            }
        }
    }

    if let Some(&last) = data.last() {
        store.put(base + data.len() * 8 - 1, last & 1 == 1);
    }

    Ok(())
}

fn get_inner<S: FieldStore + ?Sized>(
    store: &S,
    offset: usize,
    ty: FieldType,
    opts: FieldOptions,
) -> i128 {
    decode(load(store, offset, ty, opts.endian), ty)
}

fn incr_inner<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    delta: i128,
    overflow: Overflow,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    let current = get_inner(store, offset, ty, opts);
    let new = add(current, delta, ty, overflow)?;

    store_raw(store, offset, ty, opts.endian, encode(new, ty))?;

    Ok(new)
}

fn set_inner<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    value: i128,
    overflow: Overflow,
    opts: FieldOptions,
) -> Result<i128, FieldError> {
    let new = fit(value, ty, overflow)?;
    let old = get_inner(store, offset, ty, opts);

    store_raw(store, offset, ty, opts.endian, encode(new, ty))?;

    Ok(old)
}

fn fit(
    value: i128,
    ty: FieldType,
    overflow: Overflow,
) -> Result<i128, FieldError> {
    let (min, max) = (ty.min(), ty.max());

    if (min..=max).contains(&value) {
        return Ok(value);
    }

    match overflow {
        Overflow::Fail => Err(FieldError::Overflow),
        Overflow::Sat => Ok(if value < min { min } else { max }),
        Overflow::Wrap => Ok(decode(encode(value, ty), ty)),
    }
}

/// `current + delta` under the overflow mode, correct even when the sum itself
/// overflow `i128`.
fn add(
    current: i128,
    delta: i128,
    ty: FieldType,
    overflow: Overflow,
) -> Result<i128, FieldError> {
    match current.checked_add(delta) {
        Some(sum) => fit(sum, ty, overflow),
        None => match overflow {
            Overflow::Fail => Err(FieldError::Overflow),
            Overflow::Sat => Ok(if delta > 0 { ty.max() } else { ty.min() }),
            Overflow::Wrap => Ok(decode(encode(current.wrapping_add(delta), ty), ty)),
        },
    }
}

/// Little-endian value to the stream order stored in the bitmap.
fn le_to_stream(
    value: u64,
    width: u32,
) -> u64 {
    let groups = width.div_ceil(8);
    let mut stream = 0u64;

    for j in 0..groups {
        let group = (value >> (8 * j)) & 0xFF;

        if j + 1 < groups {
            stream |= group << (width - 8 * (j + 1));
        } else {
            stream |= group;
        }
    }

    stream
}

/// Inverse of [`le_to_stream`]
fn stream_to_le(
    stream: u64,
    width: u32,
) -> u64 {
    let groups = width.div_ceil(8);
    let mut value = 0u64;

    for j in 0..groups {
        let chunk = if j + 1 < groups {
            (stream >> (width - 8 * (j + 1))) & 0xFF
        } else {
            stream & mask(width - 8 * (groups - 1))
        };

        value |= chunk << (8 * j);
    }

    value
}

/// Writes the raw `width` bits of a field.
fn store_raw<S: FieldStore + ?Sized>(
    store: &mut S,
    offset: usize,
    ty: FieldType,
    endian: Endianness,
    raw: u64,
) -> Result<(), FieldError> {
    let w = usize::from(ty.width);

    if offset.is_multiple_of(8) && w.is_multiple_of(8) {
        let n = w / 8;
        let mut buf = [0u8; 8];

        match endian {
            Endianness::Big => buf[..n].copy_from_slice(&raw.to_be_bytes()[8 - n..]),
            Endianness::Little => buf[..n].copy_from_slice(&raw.to_le_bytes()[..n]),
        }

        store.write_window(offset / 8, &buf[..n])?;

        return Ok(());
    }

    let stream = match endian {
        Endianness::Big => raw,
        Endianness::Little => le_to_stream(raw, w as u32),
    };

    let first = offset / 8;
    let n = (offset + w - 1) / 8 - first + 1;
    let mut buf = [0u8; 9];

    store.read_window(first, &mut buf[..n]);

    let mut acc = buf[..n]
        .iter()
        .fold(0u128, |a, &b| (a << 8) | u128::from(b));
    let shift = n * 8 - offset % 8 - w;

    acc = (acc & !(u128::from(mask(w as u32)) << shift)) | (u128::from(stream) << shift);

    for (i, byte) in buf[..n].iter_mut().enumerate() {
        *byte = (acc >> (8 * (n - 1 - i))) as u8;
    }

    store.write_window(first, &buf[..n])
}

/// Reads the raw `width` bits of a field.
fn load<S: FieldStore + ?Sized>(
    store: &S,
    offset: usize,
    ty: FieldType,
    endian: Endianness,
) -> u64 {
    let w = usize::from(ty.width);

    if offset.is_multiple_of(8) && w.is_multiple_of(8) {
        let n = w / 8;
        let mut buf = [0u8; 8];

        store.read_window(offset / 8, &mut buf[..n]);

        return match endian {
            Endianness::Big => buf[..n].iter().fold(0, |a, &b| (a << 8) | u64::from(b)),
            Endianness::Little => buf[..n]
                .iter()
                .rev()
                .fold(0, |a, &b| (a << 8) | u64::from(b)),
        };
    }

    let first = offset / 8;
    let n = (offset + w - 1) / 8 - first + 1;
    let mut buf = [0u8; 9];

    store.read_window(first, &mut buf[..n]);

    let acc = buf[..n]
        .iter()
        .fold(0u128, |a, &b| (a << 8) | u128::from(b));
    let shift = n * 8 - offset % 8 - w;
    let stream = ((acc >> shift) as u64) & mask(w as u32);

    match endian {
        Endianness::Big => stream,
        Endianness::Little => stream_to_le(stream, w as u32),
    }
}

fn validate(
    offset: usize,
    ty: FieldType,
    opts: FieldOptions,
) -> Result<(), FieldError> {
    let end = (offset as u64)
        .checked_add(u64::from(ty.width))
        .ok_or(FieldError::OffsetOutOfRange)?;

    if end > MAX_FIELD_END_BITS {
        return Err(FieldError::OffsetOutOfRange);
    }

    let aligned = match opts.alignment {
        Alignment::Any => true,
        Alignment::Slot => offset.is_multiple_of(usize::from(ty.width)),
        Alignment::Byte => offset.is_multiple_of(8),
    };

    if !aligned {
        return Err(FieldError::Unaligned {
            offset,
            width: ty.width,
        });
    }

    if opts.endian == Endianness::Little
        && (!offset.is_multiple_of(8) || !ty.width.is_multiple_of(8))
    {
        return Err(FieldError::UnsupportedLittleEndian {
            offset,
            width: ty.width,
        });
    }

    Ok(())
}

impl_field_methods!(Bitmap);
impl_field_methods!(CompressedBitmap);
impl_field_methods!(AdaptiveBitmap);

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn le_stream_conversion_roundtrip() {
        let mut state = 3;
        for width in 1..=64u32 {
            for _ in 0..50 {
                let value = next(&mut state) & mask(width);
                assert_eq!(stream_to_le(le_to_stream(value, width), width), value);
            }
        }
    }

    #[test]
    fn decode_sign_extends() {
        let ty = FieldType::new(true, 4).unwrap();
        assert_eq!(decode(0b1111, ty), -1);
        assert_eq!(decode(0b0111, ty), 7);
        let tu = FieldType::new(false, 4).unwrap();
        assert_eq!(decode(0b1111, tu), 15);
    }

    #[test]
    fn encode_masks_to_width() {
        let ty = FieldType::new(false, 4).unwrap();
        assert_eq!(encode(-1, ty), 0b1111);
        assert_eq!(encode(255, ty), 0b1111);
    }
}
