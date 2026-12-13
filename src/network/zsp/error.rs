//! Version Error.

use std::fmt;

use crate::{zsp::ZspFrame, ZspDecodeError, ZspEncodeError};

/// Errors produced by versioning, negotiation and migration.
#[derive(Debug)]
pub enum VersionError {
    /// The handshake message was malformed
    InvalidHello(String),

    /// The client and server version ranges do not overlap
    NoCommonVersion {
        /// Lowest version the client accepts
        client_min: u16,

        /// Highest version the client accepts
        client_max: u16,

        /// Lowest version the server accepts
        server_min: u16,

        /// Highest version the server accepts
        server_max: u16,
    },

    /// A version number that this build does not support
    UnsupportedVersion(u16),

    /// The peer rejected the handshake with this message
    Rejected(String),

    /// Decoding failed during migration
    Decode(ZspDecodeError),

    /// Encoding failed during migration
    Encode(ZspEncodeError),

    /// Input ended before a complete frame was read
    Incomplete,

    /// Extra bytes followed the frame (number of bytes)
    TrailingBytes(usize),
}

impl VersionError {
    /// Convert a handshake failure into the error frame sent to the client.
    #[must_use]
    pub fn to_frame(&self) -> ZspFrame<'static> {
        ZspFrame::FrameError(format!("NOPROTO {self}"))
    }
}

impl From<ZspDecodeError> for VersionError {
    fn from(e: ZspDecodeError) -> Self {
        Self::Decode(e)
    }
}

impl From<ZspEncodeError> for VersionError {
    fn from(e: ZspEncodeError) -> Self {
        Self::Encode(e)
    }
}

impl fmt::Display for VersionError {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        match self {
            Self::InvalidHello(msg) => write!(f, "invalid HELLO: {msg}"),
            Self::NoCommonVersion {
                client_min,
                client_max,
                server_min,
                server_max,
            } => write!(
                f,
                "no common protocol version (client {client_min}..={client_max}, \
                             server {server_min}..={server_max})"
            ),
            Self::UnsupportedVersion(v) => write!(f, "unsupported protocol version {v}"),
            Self::Rejected(msg) => write!(f, "handshake rejected: {msg}"),
            Self::Decode(e) => write!(f, "decode error: {e:?}"),
            Self::Encode(e) => write!(f, "encode error: {e:?}"),
            Self::Incomplete => f.write_str("incomplete frame"),
            Self::TrailingBytes(n) => write!(f, "{n} trailing byte(s) after frame"),
        }
    }
}

impl std::error::Error for VersionError {}
