//! ZDB storage format version errors.

use thiserror::Error;

use crate::engine::FormatVersion;

/// Errors related to ZDB dump format versions.
#[derive(Debug, Error)]
pub enum ZdbVersionError {
    /// The dump uses an unsupported format version.
    #[error("Unsupported ZDB dump version: {found}. Supported versions: {supported:?}")]
    UnsupportedVersion {
        /// Version found in the dump.
        found: u8,
        /// Versions supported by this build.
        supported: Vec<FormatVersion>,
    },

    /// The reader cannot read the dump version.
    #[error("Version incompatibility: reader {reader} cannot read dump version {dump}")]
    IncompatibleVersion {
        /// Reader format version.
        reader: FormatVersion,
        /// Dump format version.
        dump: FormatVersion,
    },

    /// The dump uses a deprecated format version.
    #[error("Deprecated version {version} detected. Please upgrade to {recommended}")]
    DeprecatedVersion {
        /// Detected deprecated version.
        version: FormatVersion,
        /// Recommended replacement version.
        recommended: FormatVersion,
    },

    /// The writer cannot produce the requested target version.
    #[error("Cannot write version {target} dump using {writer} writer")]
    WriteIncompatible {
        /// Writer format version.
        writer: FormatVersion,
        /// Requested target version.
        target: FormatVersion,
    },
}
