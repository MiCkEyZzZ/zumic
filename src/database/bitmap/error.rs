//! Error Bitmap

use std::fmt;

/// Errors of field operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    /// Width is not in `1..=64`
    InvalidWidth(u8),

    /// A type string is not like `i8` or `u16`
    InvalidType,

    /// The field would end beyond [`MAX_FIELD_END_BITS`] or the offset
    /// arithmetic overflowed.
    OffsetOutOfRange,

    /// Writing the field would grow the bitmap beyond the configured size
    /// limit.
    BitmapTooLarge {
        /// Required bitmap size in bytes.
        requested_bytes: usize,
        /// Maximum allowed bitmap size in bytes.
        limit_bytes: usize,
    },

    /// The offset does not satisfy the requested [`Alignment`]
    Unaligned {
        /// Offending bit offset
        offset: usize,

        /// Field width in bits
        width: u8,
    },

    /// Little-endian layout is only supported for byte-aligned fields whose
    /// width is a multiple of 8.
    UnsupportedLittleEndian {
        /// Offending bit offset
        offset: usize,

        /// Field width in bits
        width: u8,
    },

    /// The result does not fit the field and the mode is [`Overflow::Fail`]
    Overflow,
}

impl fmt::Display for FieldError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        match self {
            Self::InvalidWidth(w) => write!(f, "invalid field width {w}, expected 1..=64"),
            Self::InvalidType => write!(f, "invalid field type, expected like i8 or u16"),
            Self::OffsetOutOfRange => write!(f, "bit offset is out of range"),
            Self::BitmapTooLarge {
                requested_bytes,
                limit_bytes,
            } => write!(
                f,
                "bitmap would grow to {requested_bytes} bytes, limit is {limit_bytes} bytes"
            ),
            Self::Unaligned { offset, width } => {
                write!(f, "offset {offset} is not aligned for width {width}")
            }
            Self::UnsupportedLittleEndian { offset, width } => write!(
                f,
                "little-endian requires byte-aligned offset and width multiple of 8 (offset {offset}, width {width})"
            ),
            Self::Overflow => write!(f, "value does not fit the field"),
        }
    }
}

impl std::error::Error for FieldError {}
