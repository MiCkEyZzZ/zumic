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

    /// The offset does not satisfy the requested [`Alignment`]
    Unaligned {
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
            Self::Unaligned { offset, width } => {
                write!(f, "offset {offset} is not aligned for width {width}")
            }
            Self::Overflow => write!(f, "value does not fit the field"),
        }
    }
}

impl std::error::Error for FieldError {}
