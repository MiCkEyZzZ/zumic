//! Connection lifecycle states, metadata, and statistics.

use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use serde::Serialize;

/// Connection state within its lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ConnectionState {
    /// A new connection was just established.
    New,

    /// Authenticated, when AUTH is required.
    Authenticated,

    /// Processing a command.
    Processing,

    /// Idle, waiting for a command.
    Idle,

    /// Closing.
    Closing,
}

/// Connection metadata.
#[derive(Debug, Clone, Serialize)]
pub struct ConnectionMetadata {
    /// Unique connection ID.
    pub connection_id: u32,

    /// Client address.
    pub client_addr: SocketAddr,

    /// Connection time.
    #[serde(skip)]
    pub connected_at: Instant,

    /// Current state.
    pub state: ConnectionState,

    /// Number of processed commands.
    pub commands_processed: u64,

    /// Bytes sent.
    pub bytes_sent: u64,

    /// Bytes received.
    pub bytes_received: u64,

    /// Last activity time.
    #[serde(skip)]
    pub last_activity: Instant,

    /// Username, when authenticated.
    pub username: Option<String>,
}

/// Thread-safe connection statistics.
#[derive(Debug)]
pub struct ConnectionStats {
    /// Processed command counter.
    pub command_processed: AtomicU64,

    /// Bytes-sent counter.
    pub bytes_sent: AtomicU64,

    /// Bytes-received counter.
    pub bytes_received: AtomicU64,

    /// Error counter.
    pub errors: AtomicUsize,
}

/// Connection metadata snapshot sent to clients.
pub struct ConnectionSnapshot {
    /// Unique connection ID.
    pub connection_id: u32,
    /// Client address.
    pub client_addr: String,
    /// Current state.
    pub state: String,
    /// Connection uptime in seconds.
    pub uptime_secs: u64,
    /// Idle time in seconds.
    pub idle_secs: u64,
    /// Number of processed commands.
    pub commands_processed: u64,
    /// Bytes sent.
    pub bytes_sent: u64,
    /// Bytes received.
    pub bytes_received: u64,
    /// Username, when authenticated.
    pub username: Option<String>,
}

/// Internal connection information.
#[derive(Debug)]
pub struct ConnectionInfo {
    /// Shared connection metadata.
    pub metadata: Arc<parking_lot::RwLock<ConnectionMetadata>>,
    /// Shared atomic connection statistics.
    pub stats: Arc<ConnectionStats>,
}

impl ConnectionMetadata {
    /// Creates new connection metadata.
    ///
    /// Initializes state when a TCP session is established:
    /// - records the connection time,
    /// - sets the initial state,
    /// - zeroes the activity counters,
    /// - leaves the username unset.
    ///
    /// # Returns
    /// - `Self`, initialized in the `New` state.
    #[must_use]
    pub fn new(
        connection_id: u32,
        client_addr: SocketAddr,
    ) -> Self {
        let now = Instant::now();
        Self {
            connection_id,
            client_addr,
            connected_at: now,
            state: ConnectionState::New,
            commands_processed: 0,
            bytes_sent: 0,
            bytes_received: 0,
            last_activity: now,
            username: None,
        }
    }

    /// Returns how long the connection has been active.
    ///
    /// Reports the time elapsed since the last activity
    /// of the connection (reading or writing data).
    ///
    /// # Returns
    /// - `Duration`, time since the last activity.
    ///
    /// # Notes
    /// - Uses `last_activity` rather than the connection time.
    /// - Can be used to detect idle connections.
    #[must_use]
    pub fn uptime(&self) -> Duration {
        self.last_activity.elapsed()
    }

    /// Returns the connection idle time.
    ///
    /// Reports the time elapsed since the last activity
    /// of the connection (reading or writing data).
    ///
    /// # Returns
    /// - `Duration`, time since the last activity.
    ///
    /// # Notes
    /// - Used to detect idle connections.
    #[must_use]
    pub fn idle_time(&self) -> Duration {
        self.last_activity.elapsed()
    }

    /// Updates the last activity time.
    ///
    /// Called on any I/O operation or command processing.
    ///
    /// # Notes
    /// - Resets the idle timer.
    /// - Uses the current time (`Instant::now()`).
    pub fn update_activity(&mut self) {
        self.last_activity = Instant::now();
    }

    /// Increments the processed command counter.
    ///
    /// Called after a client command is processed successfully.
    ///
    /// # Notes
    /// - Used for statistics and load monitoring.
    pub const fn increment_commands(&mut self) {
        self.commands_processed += 1;
    }

    /// Increments the bytes-sent counter.
    ///
    /// Accounts for data sent to the client.
    ///
    /// # Parameters
    /// - `bytes`: number of bytes sent.
    ///
    /// # Notes
    /// - Used for statistics and throughput accounting.
    pub const fn add_bytes_sent(
        &mut self,
        bytes: u64,
    ) {
        self.bytes_sent += bytes;
    }

    /// Increments the bytes-received counter.
    ///
    /// Accounts for data received from the client.
    ///
    /// # Parameters
    /// - `bytes`: number of bytes received.
    ///
    /// # Notes
    /// - Used for statistics and load analysis.
    pub const fn add_bytes_received(
        &mut self,
        bytes: u64,
    ) {
        self.bytes_received += bytes;
    }

    /// Sets the current connection state.
    ///
    /// Tracks stages of the connection lifecycle.
    ///
    /// # Parameters
    /// - `state`: new connection state.
    ///
    /// # Notes
    /// - Does not validate state transitions.
    pub const fn set_state(
        &mut self,
        state: ConnectionState,
    ) {
        self.state = state;
    }

    /// Sets the connection username.
    ///
    /// Marks the connection as authenticated.
    ///
    /// # Parameters
    /// - `username`: username.
    ///
    /// # Notes
    /// - Sets the connection state to `Authenticated`.
    /// - Overwrites any previously set username.
    pub fn set_username(
        &mut self,
        username: String,
    ) {
        self.username = Some(username);
        self.state = ConnectionState::Authenticated;
    }
}

impl ConnectionStats {
    /// Creates new connection statistics.
    ///
    /// Initializes all counters to zero.
    /// The structure is safe to use
    /// in a multithreaded environment.
    ///
    /// # Returns
    /// - `Self`, initialized connection statistics.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            command_processed: AtomicU64::new(0),
            bytes_sent: AtomicU64::new(0),
            bytes_received: AtomicU64::new(0),
            errors: AtomicUsize::new(0),
        }
    }

    /// Increments the processed command counter.
    ///
    /// Called after a client command is processed successfully.
    ///
    /// # Notes
    /// - Uses an atomic operation with `Relaxed` ordering.
    /// - Intended for high-frequency statistics updates.
    pub fn increment_commands(&self) {
        self.command_processed.fetch_add(1, Ordering::Relaxed);
    }

    /// Increments the bytes-sent counter.
    ///
    /// Accounts for data sent to the client.
    ///
    /// # Parameters
    /// - `bytes`: number of bytes sent.
    ///
    /// # Notes
    /// - Uses an atomic operation with `Relaxed` ordering.
    pub fn add_bytes_sent(
        &self,
        bytes: u64,
    ) {
        self.bytes_sent.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Increments the bytes-received counter.
    ///
    /// Accounts for data received from the client.
    ///
    /// # Parameters
    /// - `bytes`: number of bytes received.
    ///
    /// # Notes
    /// - Uses an atomic operation with `Relaxed` ordering.
    pub fn add_bytes_received(
        &self,
        bytes: u64,
    ) {
        self.bytes_received.fetch_add(bytes, Ordering::Relaxed);
    }

    /// Increments the connection error counter.
    ///
    /// Called when command processing or I/O fails.
    ///
    /// # Notes
    /// - Used to monitor connection stability.
    /// - Uses an atomic update with `Relaxed` ordering.
    pub fn increment_errors(&self) {
        self.errors.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns the number of processed commands.
    ///
    /// # Returns
    /// - `u64`: total processed commands.
    pub fn get_commands(&self) -> u64 {
        self.command_processed.load(Ordering::Relaxed)
    }

    /// Returns the total bytes sent.
    ///
    /// # Returns
    /// - `u64`: bytes sent to the client.
    pub fn get_bytes_sent(&self) -> u64 {
        self.bytes_sent.load(Ordering::Relaxed)
    }

    /// Returns the total bytes received.
    ///
    /// # Returns
    /// - `u64`: bytes received from the client.
    pub fn get_bytes_received(&self) -> u64 {
        self.bytes_received.load(Ordering::Relaxed)
    }

    /// Returns the connection error count.
    ///
    /// # Returns
    /// - `usize`: total recorded errors.
    pub fn get_errors(&self) -> usize {
        self.errors.load(Ordering::Relaxed)
    }
}

impl ConnectionInfo {
    /// Creates new connection information.
    ///
    /// Initializes:
    /// - connection metadata with its initial state,
    /// - a thread-safe wrapper for accessing the metadata,
    /// - the atomic connection statistics.
    ///
    /// # Returns
    /// - `Self`, initialized connection information.
    #[must_use]
    pub fn new(
        connection_id: u32,
        client_addr: SocketAddr,
    ) -> Self {
        Self {
            metadata: Arc::new(parking_lot::RwLock::new(ConnectionMetadata::new(
                connection_id,
                client_addr,
            ))),
            stats: Arc::new(ConnectionStats::new()),
        }
    }

    /// Creates a snapshot of the connection state.
    ///
    /// Used to pass aggregated connection details to clients or
    /// external monitoring systems.
    ///
    /// # Returns
    /// - `ConnectionSnapshot`, a consistent connection snapshot.
    ///
    /// # Notes
    /// - Built from the current metadata.
    /// - Atomic statistics are not locked while taking the snapshot.
    #[must_use]
    pub fn snapshot(&self) -> ConnectionSnapshot {
        let meta = self.metadata.read();
        ConnectionSnapshot::from(&*meta)
    }

    /// Updates the last activity time.
    ///
    /// Thread-safe proxy for updating the connection metadata.
    ///
    /// # Notes
    /// - Uses a write lock for synchronization.
    pub fn update_activity(&self) {
        self.metadata.write().update_activity();
    }

    /// Sets the current connection state.
    ///
    /// Tracks lifecycle stages of the connection in a multithreaded
    /// environment.
    ///
    /// # Notes
    /// - The operation is thread-safe.
    pub fn set_state(
        &self,
        state: ConnectionState,
    ) {
        self.metadata.write().set_state(state);
    }

    /// Records a connection error.s processing of a client command.
    ///
    /// Updates:
    /// - command counters,
    /// - transferred data volumes,
    /// - the last activity time.
    ///
    /// Both the connection metadata and the atomic statistics are updated.
    ///
    /// # Notes
    /// - Uses a write lock for metadata.
    /// - Atomic counters are updated without locks.
    pub fn record_command(
        &self,
        bytes_received: u64,
        bytes_sent: u64,
    ) {
        let mut meta = self.metadata.write();
        meta.increment_commands();
        meta.add_bytes_received(bytes_received);
        meta.add_bytes_sent(bytes_sent);
        meta.update_activity();

        // Also update the atomic counters.
        self.stats.increment_commands();
        self.stats.add_bytes_received(bytes_received);
        self.stats.add_bytes_sent(bytes_sent);
    }

    /// Records a connection error.
    pub fn record_error(&self) {
        self.stats.increment_errors();
    }
}

impl std::fmt::Display for ConnectionState {
    /// Formats the connection state as a human-readable string.
    ///
    /// Used for:
    /// - logging,
    /// - building client responses,
    /// - creating connection snapshots.
    ///
    /// String representations:
    /// - `new`
    /// - `authenticated`
    /// - `processing`
    /// - `idle`
    /// - `closing`
    ///
    /// # Notes
    /// - The format is stable and intended for external use.
    fn fmt(
        &self,
        f: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        match self {
            Self::New => write!(f, "new"),
            Self::Authenticated => write!(f, "authenticated"),
            Self::Processing => write!(f, "processing"),
            Self::Idle => write!(f, "idle"),
            Self::Closing => write!(f, "closing"),
        }
    }
}

impl From<&ConnectionMetadata> for ConnectionSnapshot {
    /// Builds a connection snapshot from metadata.
    ///
    /// Converts the internal connection representation into a structure
    /// suitable for sending to clients or external monitoring systems.
    ///
    /// # Parameters
    /// - `meta`: reference to the connection metadata.
    ///
    /// # Returns
    /// - `ConnectionSnapshot`, a serializable connection snapshot.
    ///
    /// # Notes
    /// - Durations are converted to seconds.
    /// - The address and state are converted to strings.
    fn from(meta: &ConnectionMetadata) -> Self {
        Self {
            connection_id: meta.connection_id,
            client_addr: meta.client_addr.to_string(),
            state: meta.state.to_string(),
            uptime_secs: meta.uptime().as_secs(),
            idle_secs: meta.idle_time().as_secs(),
            commands_processed: meta.commands_processed,
            bytes_sent: meta.bytes_sent,
            bytes_received: meta.bytes_received,
            username: meta.username.clone(),
        }
    }
}

impl Default for ConnectionStats {
    /// Creates connection statistics with all counters set to zero.
    ///
    /// Equivalent to [`ConnectionStats::new`].
    ///
    /// # Returns
    /// - `Self`, initialized statistics.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;

    #[test]
    fn test_connection_state_display() {
        assert_eq!(ConnectionState::New.to_string(), "new");
        assert_eq!(ConnectionState::Authenticated.to_string(), "authenticated");
        assert_eq!(ConnectionState::Processing.to_string(), "processing");
        assert_eq!(ConnectionState::Idle.to_string(), "idle");
        assert_eq!(ConnectionState::Closing.to_string(), "closing");
    }

    #[test]
    fn test_connection_metadata_creation() {
        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let meta = ConnectionMetadata::new(1, addr);

        assert_eq!(meta.connection_id, 1);
        assert_eq!(meta.client_addr, addr);
        assert_eq!(meta.state, ConnectionState::New);
        assert_eq!(meta.commands_processed, 0);
        assert_eq!(meta.bytes_sent, 0);
        assert_eq!(meta.bytes_received, 0);
        assert!(meta.username.is_none());
    }

    #[test]
    fn test_connection_metadata_updates() {
        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let mut meta = ConnectionMetadata::new(1, addr);

        meta.increment_commands();

        assert_eq!(meta.commands_processed, 1);

        meta.add_bytes_sent(100);
        meta.add_bytes_received(50);

        assert_eq!(meta.bytes_sent, 100);
        assert_eq!(meta.bytes_received, 50);

        meta.set_state(ConnectionState::Processing);

        assert_eq!(meta.state, ConnectionState::Processing);

        meta.set_username("testuser".to_string());

        assert_eq!(meta.username, Some("testuser".to_string()));
        assert_eq!(meta.state, ConnectionState::Authenticated);
    }

    #[test]
    fn test_connection_stats_atomic() {
        let stats = ConnectionStats::new();

        stats.increment_commands();
        stats.increment_commands();

        assert_eq!(stats.get_commands(), 2);

        stats.add_bytes_sent(100);
        stats.add_bytes_sent(50);

        assert_eq!(stats.get_bytes_sent(), 150);

        stats.add_bytes_received(200);

        assert_eq!(stats.get_bytes_received(), 200);

        stats.increment_errors();

        assert_eq!(stats.get_errors(), 1);
    }

    #[test]
    fn test_connection_info() {
        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let info = ConnectionInfo::new(1, addr);

        info.set_state(ConnectionState::Processing);
        {
            let meta = info.metadata.read();

            assert_eq!(meta.state, ConnectionState::Processing);
        }

        info.record_command(50, 100);
        {
            let meta = info.metadata.read();

            assert_eq!(meta.commands_processed, 1);
            assert_eq!(meta.bytes_received, 50);
            assert_eq!(meta.bytes_sent, 100);
        }

        assert_eq!(info.stats.get_commands(), 1);
        assert_eq!(info.stats.get_bytes_received(), 50);
        assert_eq!(info.stats.get_bytes_sent(), 100);

        info.record_error();

        assert_eq!(info.stats.get_errors(), 1);
    }

    #[test]
    fn test_connection_snapshot() {
        let addr: SocketAddr = "127.0.0.1:1234".parse().unwrap();
        let info = ConnectionInfo::new(42, addr);

        info.record_command(100, 200);
        info.set_state(ConnectionState::Idle);

        let snapshot = info.snapshot();

        assert_eq!(snapshot.connection_id, 42);
        assert_eq!(snapshot.client_addr, "127.0.0.1:1234");
        assert_eq!(snapshot.state, "idle");
        assert_eq!(snapshot.commands_processed, 1);
        assert_eq!(snapshot.bytes_sent, 200);
        assert_eq!(snapshot.bytes_received, 100);
    }
}
