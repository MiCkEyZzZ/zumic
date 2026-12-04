//! Thread-safe metrics collection for [`HyperLogLog`] usage.
//!
//! Tracks created instances, sparse/dense counts, conversions, operations, and
//! memory usage through atomics, with snapshot helpers for reporting.

use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Arc,
};

use serde::{Deserialize, Serialize};

/// Shared, cloneable [`HyperLogLog`] metrics collector.
#[derive(Debug, Clone)]
pub struct HllMetrics {
    /// Shared atomic counters.
    inner: Arc<HllMetricsInner>,
}

/// Atomic counters backing an [`HllMetrics`] collector.
#[derive(Debug)]
pub struct HllMetricsInner {
    /// Total number of HLL instances created.
    total_created: AtomicUsize,

    /// Current number of sparse HLL instances.
    sparse_count: AtomicUsize,

    /// Current number of dense HLL instances.
    dense_count: AtomicUsize,

    /// Number of sparse-to-dense conversions.
    sparse_to_dense_conversions: AtomicU64,

    /// Total number of `add` operations.
    total_adds: AtomicU64,

    /// Total number of `merge` operations.
    total_merges: AtomicU64,

    /// Total number of cardinality estimations.
    total_estimations: AtomicU64,

    /// Total tracked memory usage in bytes.
    total_memory_bytes: AtomicUsize,
}

/// Immutable point-in-time snapshot of [`HllMetrics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HllMetricsSnapshot {
    /// Total number of HLL instances created.
    pub total_created: usize,

    /// Current number of sparse HLL instances.
    pub sparse_count: usize,

    /// Current number of dense HLL instances.
    pub dense_count: usize,

    /// Number of sparse-to-dense conversions.
    pub sparse_to_dense_conversions: u64,

    /// Total number of `add` operations.
    pub total_adds: u64,

    /// Total number of `merge` operations.
    pub total_merges: u64,

    /// Total number of cardinality estimations.
    pub total_estimations: u64,

    /// Total tracked memory usage in bytes.
    pub total_memory_bytes: usize,
}

impl HllMetrics {
    /// Creates a new metrics collector with all counters at zero.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(HllMetricsInner {
                total_created: AtomicUsize::new(0),
                sparse_count: AtomicUsize::new(0),
                dense_count: AtomicUsize::new(0),
                sparse_to_dense_conversions: AtomicU64::new(0),
                total_adds: AtomicU64::new(0),
                total_merges: AtomicU64::new(0),
                total_estimations: AtomicU64::new(0),
                total_memory_bytes: AtomicUsize::new(0),
            }),
        }
    }

    /// Records the creation of a new sparse HLL.
    pub fn on_create_sparse(&self) {
        self.inner.total_created.fetch_add(1, Ordering::Relaxed);
        self.inner.sparse_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a sparse-to-dense conversion.
    // IMPORTANT:
    // `sparse_count` is decremented safely without risking underflow.
    // We do not use `fetch_sub(1)`, because concurrent calls could otherwise
    // drive the counter from 0 to `usize::MAX`.
    // Instead, `try_update` with `saturating_sub(1)` guarantees:
    // - the counter can never become negative
    // - correct behavior even under thread races
    // - no non-deterministic state.
    pub fn on_sparse_to_dense_conversion(
        &self,
        memory_increase: usize,
    ) {
        // Атомарно уменьшаем количество sparse HLL,
        // не допуская underflow при значении 0.
        self.inner
            .sparse_count
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                Some(v.saturating_sub(1))
            })
            .ok();

        // Увеличиваем количество dense HLL
        self.inner.dense_count.fetch_add(1, Ordering::Relaxed);
        // Регистрируем сам факт конверсии
        self.inner
            .sparse_to_dense_conversions
            .fetch_add(1, Ordering::Relaxed);
        // Учитываем рост потребляемой памяти
        self.inner
            .total_memory_bytes
            .fetch_add(memory_increase, Ordering::Relaxed);
    }

    /// Records an `add` operation.
    pub fn on_add(&self) {
        self.inner.total_adds.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a `merge` operation.
    pub fn on_merge(&self) {
        self.inner.total_merges.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a cardinality estimation.
    pub fn on_estimation(&self) {
        self.inner.total_estimations.fetch_add(1, Ordering::Relaxed);
    }

    /// Updates total memory consumption.
    // IMPORTANT: `try_update` with saturating arithmetic is used to provide
    // deterministic and safe behavior under concurrent updates.
    // Reasons:
    // - `total_memory_bytes` may both increase and decrease
    // - direct `fetch_add` / `fetch_sub` is unsafe when decreasing, since it can
    //   underflow (0 -> `usize::MAX`)
    // - `try_update` implements an atomic load + CAS loop, guaranteeing a correct
    //   update even under thread races.
    // Behavior:
    // - with `delta > 0` memory grows;
    // - with `delta < 0` memory shrinks, but never below 0;
    // - the counter never overflows or enters an invalid state.
    // `Ordering::Relaxed` is intentional: these are metrics, not a logic
    // invariant, so strict cross-thread synchronization is not required.
    pub fn update_memory(
        &self,
        delta: isize,
    ) {
        let magnitude = delta.unsigned_abs();

        self.inner
            .total_memory_bytes
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
                if delta >= 0 {
                    Some(v.saturating_add(magnitude))
                } else {
                    Some(v.saturating_sub(magnitude))
                }
            })
            .ok();
    }

    /// Returns an immutable snapshot of the current counters.
    #[must_use]
    pub fn snapshot(&self) -> HllMetricsSnapshot {
        HllMetricsSnapshot {
            total_created: self.inner.total_created.load(Ordering::Relaxed),
            sparse_count: self.inner.sparse_count.load(Ordering::Relaxed),
            dense_count: self.inner.dense_count.load(Ordering::Relaxed),
            sparse_to_dense_conversions: self
                .inner
                .sparse_to_dense_conversions
                .load(Ordering::Relaxed),
            total_adds: self.inner.total_adds.load(Ordering::Relaxed),
            total_merges: self.inner.total_merges.load(Ordering::Relaxed),
            total_estimations: self.inner.total_estimations.load(Ordering::Relaxed),
            total_memory_bytes: self.inner.total_memory_bytes.load(Ordering::Relaxed),
        }
    }

    /// Resets all metrics to their initial state.
    // IMPORTANT: `reset` does not synchronize with other threads. If metrics are
    // updated concurrently, values may change immediately after the reset.
    pub fn reset(&self) {
        self.inner.total_created.store(0, Ordering::Relaxed);
        self.inner.sparse_count.store(0, Ordering::Relaxed);
        self.inner.dense_count.store(0, Ordering::Relaxed);
        self.inner
            .sparse_to_dense_conversions
            .store(0, Ordering::Relaxed);
        self.inner.total_adds.store(0, Ordering::Relaxed);
        self.inner.total_merges.store(0, Ordering::Relaxed);
        self.inner.total_estimations.store(0, Ordering::Relaxed);
        self.inner.total_memory_bytes.store(0, Ordering::Relaxed);
    }
}

impl HllMetricsSnapshot {
    /// Computes the average memory size of an HLL.
    #[must_use]
    pub fn average_memory_per_hll(&self) -> f64 {
        let total_hll = self.sparse_count + self.dense_count;

        if total_hll == 0 {
            0.0
        } else {
            self.total_memory_bytes as f64 / total_hll as f64
        }
    }

    /// Computes the sparse-to-dense conversion ratio.
    #[must_use]
    pub fn conversion_rate(&self) -> f64 {
        if self.total_created == 0 {
            0.0
        } else {
            self.sparse_to_dense_conversions as f64 / self.total_created as f64
        }
    }

    /// Computes the share of sparse HLLs among all live instances.
    #[must_use]
    pub fn sparse_ratio(&self) -> f64 {
        let total = self.sparse_count + self.dense_count;

        if total == 0 {
            0.0
        } else {
            self.sparse_count as f64 / total as f64
        }
    }
}

impl Default for HllMetrics {
    /// Creates a new metrics collector by default.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn test_metrics_creation() {
        let metrics = HllMetrics::new();
        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.total_created, 0);
        assert_eq!(snapshot.sparse_count, 0);
        assert_eq!(snapshot.dense_count, 0);
    }

    #[test]
    fn test_on_create_sparse() {
        let metrics = HllMetrics::new();

        metrics.on_create_sparse();
        metrics.on_create_sparse();

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.total_created, 2);
        assert_eq!(snapshot.sparse_count, 2);
        assert_eq!(snapshot.dense_count, 0);
    }

    #[test]
    fn test_on_sparse_to_dense_conversion() {
        let metrics = HllMetrics::new();

        metrics.on_create_sparse();
        metrics.on_sparse_to_dense_conversion(12288);

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.sparse_count, 0);
        assert_eq!(snapshot.dense_count, 1);
        assert_eq!(snapshot.sparse_to_dense_conversions, 1);
        assert_eq!(snapshot.total_memory_bytes, 12288);
    }

    #[test]
    fn test_operations_tracking() {
        let metrics = HllMetrics::new();

        metrics.on_add();
        metrics.on_add();
        metrics.on_merge();
        metrics.on_estimation();

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.total_adds, 2);
        assert_eq!(snapshot.total_merges, 1);
        assert_eq!(snapshot.total_estimations, 1);
    }

    #[test]
    fn test_memory_update() {
        let metrics = HllMetrics::new();

        metrics.update_memory(1000);
        metrics.update_memory(500);
        metrics.update_memory(-200);

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.total_memory_bytes, 1300);
    }

    #[test]
    fn test_snapshot_calculations() {
        let snapshot = HllMetricsSnapshot {
            total_created: 100,
            sparse_count: 70,
            dense_count: 30,
            sparse_to_dense_conversions: 25,
            total_adds: 1000,
            total_merges: 50,
            total_estimations: 100,
            total_memory_bytes: 500_000,
        };

        assert!((snapshot.average_memory_per_hll() - 5000.0).abs() < 1e-10);
        assert!((snapshot.conversion_rate() - 0.25).abs() < 1e-10);
        assert!((snapshot.sparse_ratio() - 0.7).abs() < 1e-10);
    }

    #[test]
    fn test_reset() {
        let metrics = HllMetrics::new();

        metrics.on_create_sparse();
        metrics.on_add();
        metrics.on_merge();

        let snapshot_before = metrics.snapshot();

        assert!(snapshot_before.total_created > 0);

        metrics.reset();

        let snapshot_after = metrics.snapshot();

        assert_eq!(snapshot_after.total_created, 0);
        assert_eq!(snapshot_after.total_adds, 0);
        assert_eq!(snapshot_after.total_merges, 0);
    }

    #[test]
    fn test_thread_safety() {
        let metricss = HllMetrics::new();
        let metrics_clone = metricss.clone();

        let t = thread::spawn(move || {
            for _ in 0..1000 {
                metrics_clone.on_add();
            }
        });

        for _ in 0..1000 {
            metricss.on_add();
        }

        t.join().unwrap();

        let snapshot = metricss.snapshot();

        assert_eq!(snapshot.total_adds, 2000);
    }

    #[test]
    fn test_sparse_to_dense_underflow_protection() {
        let metrics = HllMetrics::new();

        // Конверсия без предварительного create_sparse
        metrics.on_sparse_to_dense_conversion(1024);

        let snapshot = metrics.snapshot();

        // Главное: sparse_count НЕ ушёл в usize::MAX
        assert_eq!(snapshot.sparse_count, 0);
        assert_eq!(snapshot.dense_count, 1);
        assert_eq!(snapshot.sparse_to_dense_conversions, 1);
        assert_eq!(snapshot.total_memory_bytes, 1024);
    }

    #[test]
    fn test_update_memory_does_not_underflow() {
        let metrics = HllMetrics::new();

        metrics.update_memory(-10_000);

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.total_memory_bytes, 0);
    }

    #[test]
    fn test_multiple_sparse_to_dense_conversions_concurrently() {
        let metrics = HllMetrics::new();

        // Создаём меньше sparse, чем будет конверсий
        for _ in 0..10 {
            metrics.on_create_sparse();
        }

        let metrics_clone = metrics.clone();

        let t1 = std::thread::spawn(move || {
            for _ in 0..20 {
                metrics_clone.on_sparse_to_dense_conversion(100);
            }
        });

        for _ in 0..20 {
            metrics.on_sparse_to_dense_conversion(100);
        }

        t1.join().unwrap();

        let snapshot = metrics.snapshot();

        assert_eq!(snapshot.sparse_count, 0);
        assert!(snapshot.dense_count >= snapshot.sparse_to_dense_conversions as usize);
        assert_eq!(
            snapshot.total_memory_bytes,
            snapshot.sparse_to_dense_conversions as usize * 100
        );
    }

    #[test]
    fn test_snapshot_calculations_on_empty_metrics() {
        let snapshot = HllMetrics::new().snapshot();

        assert!(snapshot.average_memory_per_hll().abs() < 1e-10);
        assert!(snapshot.conversion_rate().abs() < 1e-10);
        assert!(snapshot.sparse_ratio().abs() < 1e-10);
    }
}
