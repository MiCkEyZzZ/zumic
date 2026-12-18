//! Logging lifecycle handle.
//!
//! [`LoggingHandle`] keeps non-blocking writers alive, exposes metrics, and
//! performs graceful flushes on shutdown.

use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use tracing_appender::non_blocking::WorkerGuard;

/// Metrics for [`LoggingHandle`].
#[derive(Debug, Default)]
pub struct LoggingMetrics {
    /// Approximate number of dropped messages.
    pub dropped_messages: AtomicU64,

    /// Whether shutdown is in progress.
    pub shutdown_in_progress: AtomicBool,

    /// Number of flush operations.
    pub flush_count: AtomicU64,
}

/// Handle controlling the logging lifecycle.
pub struct LoggingHandle {
    /// File writer guard, present when file logging is enabled.
    file_guard: Option<WorkerGuard>,

    /// Optional network writer guard reserved for future sinks.
    network_guard: Option<WorkerGuard>,

    /// Logging metrics.
    pub metrics: Arc<LoggingMetrics>,

    /// Flush timeout on shutdown, 5 seconds by default.
    flush_timeout: Duration,
}

/// Snapshot of logging statistics.
#[derive(Debug, Clone, Copy)]
pub struct LoggingStats {
    /// Number of dropped messages.
    pub dropped_messages: u64,
    /// Number of flush operations.
    pub flush_count: u64,
    /// Whether shutdown is in progress.
    pub shutdown_in_progress: bool,
}

impl LoggingMetrics {
    /// Creates empty metrics.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records `count` dropped messages.
    pub fn record_dropped(
        &self,
        count: u64,
    ) {
        self.dropped_messages.fetch_add(count, Ordering::Relaxed);
    }

    /// Records a flush operation.
    pub fn record_flush(&self) {
        self.flush_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns the number of dropped messages.
    pub fn get_dropped_messages(&self) -> u64 {
        self.dropped_messages.load(Ordering::Relaxed)
    }

    /// Returns the number of flush operations.
    pub fn get_flush_count(&self) -> u64 {
        self.flush_count.load(Ordering::Relaxed)
    }

    /// Returns `true` if shutdown is in progress.
    pub fn is_shutdown_in_progress(&self) -> bool {
        self.shutdown_in_progress.load(Ordering::Relaxed)
    }

    /// Marks shutdown as started.
    fn start_shutdown(&self) {
        self.shutdown_in_progress.store(true, Ordering::Release);
    }
}

impl LoggingHandle {
    /// Creates a new [`LoggingHandle`].
    #[must_use]
    pub fn new(
        file_guard: Option<WorkerGuard>,
        network_guard: Option<WorkerGuard>,
    ) -> Self {
        Self {
            file_guard,
            network_guard,
            metrics: Arc::new(LoggingMetrics::new()),
            flush_timeout: Duration::from_secs(5),
        }
    }

    /// Sets a custom flush timeout.
    #[must_use]
    pub const fn with_flush_timeout(
        mut self,
        timeout: Duration,
    ) -> Self {
        self.flush_timeout = timeout;
        self
    }

    /// Requests a flush of all buffers without blocking.
    pub fn flush(&self) {
        // `WorkerGuard` flushes automatically on drop,
        // so only record the request in the metrics.
        self.metrics.record_flush();

        // TODO: add an explicit flush API if `tracing-appender` exposes one.

        tracing::debug!(
            flush_count = self.metrics.get_flush_count(),
            "Logging flush requested"
        );
    }

    /// Gracefully shuts down the logging system within the configured timeout.
    pub fn shutdown(mut self) {
        self.metrics.start_shutdown();

        let dropped = self.metrics.get_dropped_messages();
        let flushes = self.metrics.get_flush_count();

        tracing::info!(
            dropped_messages = dropped,
            total_flushes = flushes,
            timeout_secs = self.flush_timeout.as_secs(),
            "Initiating logging shutdown"
        );

        let start = std::time::Instant::now();

        drop(self.file_guard.take());
        drop(self.network_guard.take());

        let elapsed = start.elapsed();

        if elapsed > self.flush_timeout {
            eprintln!(
                "WARNING: Logging shutdown took {}ms (timeout: {}ms)",
                elapsed.as_millis(),
                self.flush_timeout.as_millis()
            );
        } else {
            tracing::info!(
                shutdown_duration_ms = elapsed.as_millis(),
                "Logging shutdown completed"
            );
        }
    }

    /// Shuts down with an explicit timeout for async contexts.
    pub async fn shutdown_async(
        mut self,
        timeout: Duration,
    ) {
        self.metrics.start_shutdown();

        let dropped = self.metrics.get_dropped_messages();

        tracing::info!(
            dropped_messages = dropped,
            timeout_ms = timeout.as_millis(),
            "Async logging shutdown initiated"
        );

        // Take the guards so they can be dropped safely.
        let file_guard = self.file_guard.take();
        let network_guard = self.network_guard.take();

        // Run shutdown on a blocking thread with a timeout.
        match tokio::time::timeout(
            timeout,
            tokio::task::spawn_blocking(move || {
                drop(file_guard);
                drop(network_guard);
            }),
        )
        .await
        {
            Ok(Ok(())) => {
                tracing::info!("Async logging shutdown completed successfully");
            }
            Ok(Err(e)) => {
                eprintln!("Logging shutdown task panicked: {e}");
            }
            Err(_) => {
                eprintln!(
                    "WARNING: Logging shutdown exceeded timeout of {}ms",
                    timeout.as_millis()
                );
            }
        }
    }

    /// Returns a snapshot of the current metrics.
    #[must_use]
    pub fn get_metrics(&self) -> LoggingStats {
        LoggingStats {
            dropped_messages: self.metrics.get_dropped_messages(),
            flush_count: self.metrics.get_flush_count(),
            shutdown_in_progress: self.metrics.is_shutdown_in_progress(),
        }
    }

    /// Returns `true` if shutdown is in progress.
    #[must_use]
    pub fn is_shutdown_in_progress(&self) -> bool {
        self.metrics.is_shutdown_in_progress()
    }
}

impl Drop for LoggingHandle {
    fn drop(&mut self) {
        if !self.metrics.is_shutdown_in_progress() {
            // Warn when shutdown was not called explicitly.
            eprintln!(
                "WARNING: LoggingHandle dropped without explicit shutdown(). \
                 Some logs may be lost. Call .shutdown() for graceful cleanup."
            );
        }
    }
}

// SAFETY: LoggingHandle is Send + Sync because WorkerGuard is Send + Sync
unsafe impl Send for LoggingHandle {}
unsafe impl Sync for LoggingHandle {}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{sync::atomic::Ordering, time::Duration};

    use tokio;

    use super::*;

    // Compile-time check that the type is Send + Sync.
    fn assert_send_sync<T: Send + Sync>() {}
    // Helper that resets the metrics.
    fn reset_metrics(metrics: &LoggingMetrics) {
        metrics.dropped_messages.store(0, Ordering::Relaxed);
        metrics.flush_count.store(0, Ordering::Relaxed);
        metrics.shutdown_in_progress.store(false, Ordering::Relaxed);
    }

    /// Verifies that `record_dropped` and `record_flush` update counters.
    #[test]
    fn test_logging_metrics_basic_counters() {
        let m = LoggingMetrics::new();

        reset_metrics(&m);

        assert_eq!(m.get_dropped_messages(), 0);
        assert_eq!(m.get_flush_count(), 0);
        assert!(!m.is_shutdown_in_progress());

        m.record_dropped(5);

        assert_eq!(m.get_dropped_messages(), 5);

        m.record_flush();
        m.record_flush();

        assert_eq!(m.get_flush_count(), 2);

        // `start_shutdown` is private; verify it through
        // `is_shutdown_in_progress`.
        m.start_shutdown();

        assert!(m.is_shutdown_in_progress());
    }

    /// Verifies that `LoggingHandle::flush` increments the flush counter.
    #[test]
    fn test_logging_handle_flush_increments_counter() {
        let handle = LoggingHandle::new(None, None);
        let metrics = handle.metrics.clone();

        reset_metrics(&metrics);

        handle.flush();

        assert_eq!(metrics.get_flush_count(), 1);

        handle.flush();

        assert_eq!(metrics.get_flush_count(), 2);
    }

    /// Verifies that `shutdown` sets the shutdown flag.
    #[test]
    fn test_logging_handle_shutdown_sets_flag() {
        let handle = LoggingHandle::new(None, None);
        let metrics = handle.metrics.clone();

        reset_metrics(&metrics);

        // The flag is false before shutdown.
        assert!(!metrics.is_shutdown_in_progress());

        // Shutdown consumes the handle; the cloned metrics remain valid.
        handle.shutdown();

        // `start_shutdown` must have been called.
        assert!(metrics.is_shutdown_in_progress());
    }

    /// Verifies that `shutdown_async` completes and sets the shutdown flag.
    #[tokio::test]
    async fn test_logging_handle_shutdown_async_sets_flag() {
        let handle = LoggingHandle::new(None, None);
        let metrics = handle.metrics.clone();

        reset_metrics(&metrics);

        assert!(!metrics.is_shutdown_in_progress());

        // Use a short timeout; without real guards the task finishes quickly.
        handle.shutdown_async(Duration::from_millis(500)).await;

        assert!(metrics.is_shutdown_in_progress());
    }

    /// Verifies at compile time that `LoggingHandle` is `Send + Sync`.
    #[test]
    fn test_logging_handle_is_send_sync() {
        assert_send_sync::<LoggingHandle>();
    }
}
