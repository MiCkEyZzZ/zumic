//! Pub/sub error types.

use thiserror::Error;
use tokio::sync::broadcast;

/// Error returned by blocking receives such as `recv()`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RecvError {
    /// The channel is closed.
    #[error("channel is closed")]
    Closed,

    /// The operation exceeded its timeout.
    #[error("operation exceeded the specified timeout")]
    Timeout,

    /// Message serialization or deserialization failed.
    #[error("message serialization/deserialization error: {0}")]
    SerializationError(String),

    /// The receiver lagged behind.
    #[error("receiver lagged behind by {0} messages")]
    Lagged(u64),

    /// Invalid glob pattern for a subscription.
    #[error("invalid glob pattern for subscription: {0}")]
    InvalidPattern(String),

    /// The channel does not exist.
    #[error("channel not found (attempt to operate on a non-existent channel): {0}")]
    ChannelNotFound(String),

    /// The channel's subscriber limit was exceeded.
    #[error("channel subscriber limit exceeded")]
    SubscriberLimitExceeded,
}

/// Error returned by non-blocking receives such as `try_recv()`.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TryRecvError {
    /// No messages are available.
    #[error("no messages available")]
    Empty,

    /// The channel is closed.
    #[error("channel is closed")]
    Closed,

    /// The receiver lagged behind.
    #[error("receiver lagged behind by {0} messages")]
    Lagged(u64),
}

// === Conversions ===

impl From<broadcast::error::RecvError> for RecvError {
    fn from(err: broadcast::error::RecvError) -> Self {
        match err {
            broadcast::error::RecvError::Closed => RecvError::Closed,
            broadcast::error::RecvError::Lagged(n) => RecvError::Lagged(n),
        }
    }
}

impl From<broadcast::error::TryRecvError> for TryRecvError {
    fn from(err: broadcast::error::TryRecvError) -> Self {
        match err {
            broadcast::error::TryRecvError::Empty => TryRecvError::Empty,
            broadcast::error::TryRecvError::Closed => TryRecvError::Closed,
            broadcast::error::TryRecvError::Lagged(n) => TryRecvError::Lagged(n),
        }
    }
}

impl From<globset::Error> for RecvError {
    fn from(err: globset::Error) -> Self {
        RecvError::InvalidPattern(err.to_string())
    }
}

/// Conversion that lifts a [`TryRecvError`] into a [`RecvError`].
///
/// `TryRecvError::Empty` maps to `RecvError::Timeout` for compatibility with
/// call sites that use `Err(e).into()` and treat an empty queue as "no
/// message".
impl From<TryRecvError> for RecvError {
    fn from(err: TryRecvError) -> Self {
        match err {
            TryRecvError::Empty => RecvError::Timeout,
            TryRecvError::Closed => RecvError::Closed,
            TryRecvError::Lagged(n) => RecvError::Lagged(n),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use globset::Glob;

    use super::*;

    #[test]
    fn test_recv_error_display() {
        assert_eq!(RecvError::Closed.to_string(), "channel is closed");
        assert_eq!(
            RecvError::Lagged(10).to_string(),
            "receiver lagged behind by 10 messages"
        );
    }

    #[test]
    fn test_try_recv_error_display() {
        assert_eq!(TryRecvError::Empty.to_string(), "no messages available");
    }

    #[test]
    fn test_broadcast_conversion() {
        let err = broadcast::error::RecvError::Closed;
        let converted: RecvError = err.into();
        assert_eq!(converted, RecvError::Closed);

        let err = broadcast::error::TryRecvError::Lagged(42);
        let converted: TryRecvError = err.into();
        assert_eq!(converted, TryRecvError::Lagged(42));
    }

    #[test]
    fn test_globset_conversion() {
        // Invalid pattern: globset error becomes `RecvError::InvalidPattern`.
        let glob_err = Glob::new("[").unwrap_err();
        let recv_err: RecvError = glob_err.into();
        match recv_err {
            RecvError::InvalidPattern(_) => {} // Expected.
            _ => panic!("Expected InvalidPattern"),
        }
    }

    #[test]
    fn test_try_recv_to_recv_conversion() {
        let err = TryRecvError::Empty;
        let recv: RecvError = err.into();
        // `Empty` is converted into `Timeout` (see the comment above).
        assert_eq!(recv, RecvError::Timeout);
    }
}
