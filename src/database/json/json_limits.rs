//! Resource limits of a JSON document.

use crate::database::json::json_error::JsonError;

/// Limits applied to documents that come from clients or from disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JsonLimits {
    /// Maximum number of nested arrays and objects. A scalar has depth 0.
    pub max_depth: usize,

    /// Maximum size of the JSON text of a document, in bytes.
    pub max_document_bytes: usize,
}

impl JsonLimits {
    /// Default limits: 128 levels, 512 MiB.
    pub const DEFAULT: Self = Self {
        max_depth: 128,
        max_document_bytes: 512 * 1024 * 1024,
    };

    /// Checks a nesting depth.
    ///
    /// # Errors
    ///
    /// - [`JsonError::DepthLimitExceeded`] if `depth` is over the limit.
    pub const fn check_depth(
        &self,
        depth: usize,
    ) -> Result<(), JsonError> {
        if depth > self.max_depth {
            return Err(JsonError::DepthLimitExceeded);
        }

        Ok(())
    }

    /// Checks a document size.
    ///
    /// # Errors
    ///
    /// - [`JsonError::SizeLimitExceeded`] if `bytes` is over the limit.
    pub const fn check_size(
        &self,
        bytes: usize,
    ) -> Result<(), JsonError> {
        if bytes > self.max_document_bytes {
            return Err(JsonError::SizeLimitExceeded);
        }

        Ok(())
    }
}

impl Default for JsonLimits {
    fn default() -> Self {
        Self::DEFAULT
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_limits_are_inclusive() {
        let limits = JsonLimits {
            max_depth: 2,
            max_document_bytes: 10,
        };

        assert_eq!(limits.check_depth(2), Ok(()));
        assert_eq!(limits.check_depth(3), Err(JsonError::DepthLimitExceeded));
        assert_eq!(limits.check_size(10), Ok(()));
        assert_eq!(limits.check_size(11), Err(JsonError::SizeLimitExceeded));
    }

    #[test]
    fn test_default_limits() {
        assert_eq!(JsonLimits::default().max_depth, 128);
    }
}
