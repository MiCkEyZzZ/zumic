//! Errors of the JSON document type.

use std::fmt;

/// Failure to build, read or change a JSON document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonError {
    /// The input is not valid JSON
    ParserError {
        /// Byte offset where invalid JSON was encountered
        position: usize,

        /// What was wrong at that offset
        message: &'static str,
    },

    /// A number is `NaN` or infinite
    NonFiniteNumber,

    /// The input is not valid UTF-8
    InvalidUtf8,

    /// Containers are nested deeper than the limit
    DepthLimitExceeded,

    /// The document is larger than the limit
    SizeLimitExceeded,

    /// An array index is outside the array
    IndexOutOfBounds,

    /// An object has no such key
    KeyNotFound(String),

    /// A path cannot be parsed
    PathInvalid(String),

    /// The operation does not apply to a value of this type
    WrongType {
        /// Type the operation needs
        expected: &'static str,

        /// Type of the value found
        found: &'static str,
    },
}

impl fmt::Display for JsonError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        match self {
            Self::ParserError { position, message } => {
                write!(f, "invalid JSON at byte {position}: {message}")
            }
            Self::NonFiniteNumber => f.write_str("number is not finite"),
            Self::InvalidUtf8 => f.write_str("input is not valid UTF-8"),
            Self::DepthLimitExceeded => f.write_str("JSON nesting depth limit exceeded"),
            Self::SizeLimitExceeded => f.write_str("JSON document size limit exceeded"),
            Self::IndexOutOfBounds => f.write_str("array index is out of bounds"),
            Self::KeyNotFound(key) => write!(f, "key not found: {key:?}"),
            Self::PathInvalid(path) => write!(f, "invalid JSON path: {path:?}"),
            Self::WrongType { expected, found } => {
                write!(f, "wrong JSON type: expected {expected}, found {found}")
            }
        }
    }
}

impl std::error::Error for JsonError {}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_includes_details() {
        let parser = JsonError::ParserError {
            position: 7,
            message: "expected ':'",
        };
        let wrong_type = JsonError::WrongType {
            expected: "array",
            found: "object",
        };

        assert_eq!(parser.to_string(), "invalid JSON at byte 7: expected ':'");
        assert_eq!(
            wrong_type.to_string(),
            "wrong JSON type: expected array, found object"
        );
    }
}
