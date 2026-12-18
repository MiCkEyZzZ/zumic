//! Sharded in-memory index with per-shard synchronization and metrics.
//!
//! This module provides a [`ShardedIndex`] that distributes key-value entries
//! across multiple shards using a keyed SipHash-based hash function.
//!
//! Each [`Shard`] stores its entries in a [`HashMap`] protected by an
//! [`RwLock`], allowing concurrent readers and exclusive writers. The index
//! supports single-key and multi-key operations, key grouping, and access to
//! individual shards.
//!
//! Optional per-shard metrics are provided through [`ShardMetrics`].
//! These metrics track key counts, read and write operations, lock wait times,
//! slow operations, and update timestamps.
//!
//! Aggregated metrics are exposed through [`ShardMetricsSnapshot`] and
//! [`GlobalShardStats`].
//!
//! # Main Components
//!
//! - [`ShardingConfig`] defines the shard count and metrics configuration.
//! - [`Shard`] represents an individual storage shard.
//! - [`ShardedIndex`] provides the sharded key-value interface.
//! - [`ShardMetrics`] collects per-shard operational metrics.
//! - [`ShardMetricsSnapshot`] provides an immutable metrics snapshot.
//! - [`GlobalShardStats`] aggregates statistics across all shards.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock, RwLock,
    },
    time::{Duration, Instant},
};

use siphasher::sip::SipHasher;

static MONO_START: OnceLock<Instant> = OnceLock::new();

/// Configuration for a [`ShardedIndex`].
#[derive(Debug, Clone)]
pub struct ShardingConfig {
    /// Number of shards used to distribute entries.
    pub num_shards: usize,

    /// Enables collection of per-shard operational metrics.
    pub enable_metrics: bool,

    /// Threshold for classifying an operation as slow, in microseconds.
    pub slow_operation_threshold_us: u64,
}

/// Atomic operational metrics collected for an individual shard.
#[derive(Debug, Default)]
pub struct ShardMetrics {
    /// Number of keys currently stored in the shard.
    pub key_count: AtomicU64,

    /// Total number of recorded read operations.
    pub read_ops: AtomicU64,

    /// Total number of recorded write operations.
    pub write_ops: AtomicU64,

    /// Cumulative read lock acquisition time, in nanoseconds.
    pub read_lock_wait_ns: AtomicU64,

    /// Cumulative write lock acquisition time, in nanoseconds.
    pub write_lock_wait_ns: AtomicU64,

    /// Number of operations exceeding the configured slow-operation threshold.
    pub slow_ops: AtomicU64,

    /// Timestamp of the most recent metrics update, in nanoseconds since the
    /// process-local monotonic start instant.
    pub last_updated: AtomicU64,
}

/// Immutable snapshot of a shard's operational metrics.
#[derive(Debug, Clone)]
pub struct ShardMetricsSnapshot {
    /// Number of keys currently stored in the shard.
    pub key_count: u64,

    /// Total number of recorded read operations.
    pub read_op: u64,

    /// Total number of recorded write operations.
    pub write_op: u64,

    /// Average read lock acquisition time, in microseconds.
    pub avg_read_lock_wait_us: f64,

    /// Average write lock acquisition time, in microseconds.
    pub avg_write_lock_wait_us: f64,

    /// Number of recorded slow operations.
    pub slow_ops: u64,

    /// Timestamp of the most recent metrics update, in nanoseconds since the
    /// process-local monotonic start instant.
    pub last_updated: u64,
}

/// Individual storage shard containing entries and optional metrics.
pub struct Shard<V> {
    /// Key-value entries stored by this shard.
    pub data: RwLock<HashMap<Vec<u8>, V>>,

    /// Optional operational metrics for this shard.
    pub metrics: Option<ShardMetrics>,

    /// Identifier assigned to this shard.
    pub id: usize,

    /// Threshold for classifying operations as slow, in microseconds.
    pub slow_op_threshold_us: u64,
}

/// Key-value index that distributes entries across multiple shards.
pub struct ShardedIndex<V> {
    /// Collection of storage shards.
    shards: Vec<Shard<V>>,

    /// Configuration used to initialize the index.
    #[allow(dead_code)]
    config: ShardingConfig,

    /// Keys used to initialize the [`SipHash`] hasher.
    hasher_seed: (u64, u64),
}

/// Aggregated operational statistics across all shards.
#[derive(Debug, Clone)]
pub struct GlobalShardStats {
    /// Total number of shards in the index.
    pub total_shards: usize,

    /// Total number of keys reported by shard metrics.
    pub total_keys: u64,

    /// Total number of recorded read operations across all shards.
    pub total_read_ops: u64,

    /// Total number of recorded write operations across all shards.
    pub total_write_ops: u64,

    /// Total number of recorded slow operations across all shards.
    pub total_slow_ops: u64,

    /// Average number of keys per shard.
    pub avg_keys_per_shard: f64,

    /// Highest key count reported by an individual shard.
    pub max_shard_keys: u64,

    /// Lowest key count reported by an individual shard.
    pub min_shard_keys: u64,
}

impl ShardMetrics {
    /// Creates a new metrics collector with all counters initialized to zero.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a read operation and its measured duration.
    pub fn record_read_op(
        &self,
        duration: Duration,
    ) {
        self.read_ops.fetch_add(1, Ordering::Relaxed);
        self.read_lock_wait_ns
            .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
        self.update_timestamp();
    }

    /// Records a write operation and its measured duration.
    pub fn record_write_op(
        &self,
        duration: Duration,
    ) {
        self.write_ops.fetch_add(1, Ordering::Relaxed);
        self.write_lock_wait_ns
            .fetch_add(duration.as_nanos() as u64, Ordering::Relaxed);
        self.update_timestamp();
    }

    /// Increments the slow-operation counter.
    pub fn record_slow_op(&self) {
        self.slow_ops.fetch_add(1, Ordering::Relaxed);
    }

    /// Increments the number of keys tracked by this shard.
    pub fn increment_key_count(&self) {
        self.key_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Decrements the number of keys tracked by this shard.
    pub fn decrement_key_count(&self) {
        self.key_count.fetch_sub(1, Ordering::Relaxed);
    }

    /// Updates the timestamp of the most recent metrics update.
    pub fn update_timestamp(&self) {
        // Initialize the process-local monotonic start instant once.
        let start = MONO_START.get_or_init(Instant::now);
        // Read elapsed nanoseconds as u128.
        let nanos_u128 = Instant::now().duration_since(*start).as_nanos();
        // Clamp to u64::MAX on overflow before converting.
        let nanos = if nanos_u128 > u128::from(u64::MAX) {
            u64::MAX
        } else {
            nanos_u128 as u64
        };

        self.last_updated.store(nanos, Ordering::Relaxed);
    }

    /// Creates an immutable snapshot of the current metrics.
    pub fn snapshot(&self) -> ShardMetricsSnapshot {
        let read_ops = self.read_ops.load(Ordering::Relaxed);
        let write_ops = self.write_ops.load(Ordering::Relaxed);
        let total_read_ns = self.read_lock_wait_ns.load(Ordering::Relaxed);
        let total_write_ns = self.write_lock_wait_ns.load(Ordering::Relaxed);

        ShardMetricsSnapshot {
            key_count: self.key_count.load(Ordering::Relaxed),
            read_op: read_ops,
            write_op: write_ops,
            avg_read_lock_wait_us: if read_ops > 0 {
                (total_read_ns as f64) / (read_ops as f64) / 1000.0
            } else {
                0.0
            },
            avg_write_lock_wait_us: if write_ops > 0 {
                (total_write_ns as f64) / (write_ops as f64) / 1000.0
            } else {
                0.0
            },
            slow_ops: self.slow_ops.load(Ordering::Relaxed),
            last_updated: self.last_updated.load(Ordering::Relaxed),
        }
    }
}

impl<V> Shard<V> {
    /// Creates an empty shard with the specified identifier and settings.
    #[must_use]
    pub fn new(
        id: usize,
        enable_metrics: bool,
        slow_op_threshold_us: u64,
    ) -> Self {
        Self {
            data: RwLock::new(HashMap::new()),
            metrics: if enable_metrics {
                Some(ShardMetrics::new())
            } else {
                None
            },
            id,
            slow_op_threshold_us,
        }
    }

    /// Executes a read operation while holding the shard's read lock.
    ///
    /// # Panics
    ///
    /// Panics if the shard's read lock is poisoned.
    pub fn read<F, R>(
        &self,
        f: F,
    ) -> R
    where
        F: FnOnce(&HashMap<Vec<u8>, V>) -> R,
    {
        let start = Instant::now();
        let guard = self.data.read().unwrap();
        let res = f(&*guard);
        drop(guard);

        if let Some(ref metrics) = self.metrics {
            metrics.record_read_op(start.elapsed());
        }
        res
    }

    /// Executes a write operation while holding the shard's write lock.
    ///
    /// # Panics
    ///
    /// Panics if the shard's write lock is poisoned.
    pub fn write<F, R>(
        &self,
        f: F,
    ) -> R
    where
        F: FnOnce(&mut HashMap<Vec<u8>, V>) -> R,
    {
        let start = Instant::now();
        let mut guard = self.data.write().unwrap();
        let res = f(&mut *guard);

        drop(guard);

        let elapsed = start.elapsed();
        if let Some(ref m) = self.metrics {
            m.record_write_op(elapsed);
            // Check the slow-operation threshold.
            if elapsed.as_micros() > u128::from(self.slow_op_threshold_us) {
                m.record_slow_op();
            }
        }
        res
    }
}

impl<V> ShardedIndex<V> {
    /// Creates a new sharded index using the supplied configuration.
    #[must_use]
    pub fn new(config: ShardingConfig) -> Self {
        let mut shards = Vec::with_capacity(config.num_shards);
        for i in 0..config.num_shards {
            shards.push(Shard::new(
                i,
                config.enable_metrics,
                config.slow_operation_threshold_us,
            ));
        }

        // Randomly seed SipHash; a deterministic seed can be added later.
        let hasher_seed = (fastrand::u64(..), fastrand::u64(..));

        Self {
            shards,
            config,
            hasher_seed,
        }
    }

    /// Calculates the shard index assigned to a key.
    #[must_use]
    pub fn shard_for_key(
        &self,
        key: &[u8],
    ) -> usize {
        let mut hasher = SipHasher::new_with_keys(self.hasher_seed.0, self.hasher_seed.1);

        key.hash(&mut hasher);

        let hash = hasher.finish() as usize;
        let n = self.shards.len();

        if n.is_power_of_two() {
            hash & (n - 1)
        } else {
            hash % n
        }
    }

    /// Returns the shard assigned to the specified key.
    #[must_use]
    pub fn get_shard(
        &self,
        key: &[u8],
    ) -> &Shard<V> {
        let id = self.shard_for_key(key);

        &self.shards[id]
    }

    /// Returns references to all shards in the index.
    #[must_use]
    pub fn all_shards(&self) -> &[Shard<V>] {
        &self.shards
    }

    /// Groups keys by their assigned shard.
    #[must_use]
    pub fn group_keys_by_shard<'a>(
        &self,
        keys: &'a [&'a [u8]],
    ) -> HashMap<usize, Vec<&'a [u8]>> {
        let mut groups: HashMap<usize, Vec<&'a [u8]>> = HashMap::new();

        for &k in keys {
            let sid = self.shard_for_key(k);
            groups.entry(sid).or_default().push(k);
        }

        groups
    }

    /// Inserts a single key and returns the previous value, if any.
    pub fn insert(
        &self,
        key: &[u8],
        value: V,
    ) -> Option<V> {
        let sid = self.shard_for_key(key);
        let shard = &self.shards[sid];
        let key_vec = key.to_vec();

        // Return the result directly.
        shard.write(|map| {
            let prev = map.insert(key_vec, value);

            if prev.is_none() {
                if let Some(m) = &shard.metrics {
                    m.increment_key_count();
                }
            }

            prev
        })
    }

    /// Removes a key and returns `true` if it existed.
    #[must_use]
    pub fn remove(
        &self,
        key: &[u8],
    ) -> bool {
        let sid = self.shard_for_key(key);
        let shard = &self.shards[sid];
        // Return the result directly.
        shard.write(|map| {
            let existed = map.remove(key).is_some();

            if existed {
                if let Some(m) = &shard.metrics {
                    m.decrement_key_count();
                }
            }

            existed
        })
    }

    /// Returns the value for a key. Requires `V: Clone`.
    #[must_use]
    pub fn get(
        &self,
        key: &[u8],
    ) -> Option<V>
    where
        V: Clone,
    {
        let sid = self.shard_for_key(key);
        let shard = &self.shards[sid];

        shard.read(|map| map.get(key).cloned())
    }

    /// Inserts multiple entries.
    ///
    /// Shards are locked in ascending id order to avoid deadlocks.
    pub fn mset(
        &self,
        entries: Vec<(Vec<u8>, V)>,
    ) {
        if entries.is_empty() {
            return;
        }

        // group per shard
        let mut groups: HashMap<usize, Vec<(Vec<u8>, V)>> = HashMap::new();

        for (k, v) in entries {
            let sid = self.shard_for_key(&k);

            groups.entry(sid).or_default().push((k, v));
        }

        // process shards in ascending order
        let mut shard_ids: Vec<usize> = groups.keys().copied().collect();

        shard_ids.sort_unstable();

        for sid in shard_ids {
            let shard = &self.shards[sid];
            let list = groups.remove(&sid).unwrap_or_default();

            shard.write(|map| {
                for (k, v) in list {
                    let existed = map.insert(k, v);

                    if existed.is_none() {
                        if let Some(m) = &shard.metrics {
                            m.increment_key_count();
                        }
                    }
                }
            });
        }
    }

    /// Reads multiple keys and returns values in the same order as `keys`.
    pub fn mget(
        &self,
        keys: &[&[u8]],
    ) -> Vec<Option<V>>
    where
        V: Clone,
    {
        if keys.is_empty() {
            return vec![];
        }

        // Group keys by shard, keeping the original index.
        let mut groups: HashMap<usize, Vec<(usize, &[u8])>> = HashMap::new();

        for (i, &k) in keys.iter().enumerate() {
            let sid = self.shard_for_key(k);
            groups.entry(sid).or_default().push((i, k));
        }

        // Preallocate the result vector.
        let mut results: Vec<Option<V>> = vec![None; keys.len()];

        // Visit shards in deterministic order.
        let mut shard_ids: Vec<usize> = groups.keys().copied().collect();

        shard_ids.sort_unstable();

        for sid in shard_ids {
            let shard = &self.shards[sid];
            // Entries for this shard.
            let list = &groups[&sid];

            // Read once and fill results by original index.
            //
            shard.read(|map| {
                for &(idx, key) in list {
                    // `HashMap<Vec<u8>, V>` supports `get(&[u8])` via
                    // `Borrow<[u8]>`.
                    results[idx] = map.get(key).cloned();
                }
            });
        }

        results
    }

    /// Collects metrics snapshots from all shards.
    #[must_use]
    pub fn collect_metrics(&self) -> Vec<ShardMetricsSnapshot> {
        self.shards
            .iter()
            .filter_map(|shard| shard.metrics.as_ref().map(ShardMetrics::snapshot))
            .collect()
    }

    /// Returns aggregated statistics across all shards.
    #[must_use]
    pub fn global_stats(&self) -> GlobalShardStats {
        let snapshots = self.collect_metrics();
        let total_keys: u64 = snapshots.iter().map(|s| s.key_count).sum();
        let total_read_ops: u64 = snapshots.iter().map(|s| s.read_op).sum();
        let total_write_ops: u64 = snapshots.iter().map(|s| s.write_op).sum();
        let total_slow_ops: u64 = snapshots.iter().map(|s| s.slow_ops).sum();
        let max_shard_keys = snapshots.iter().map(|s| s.key_count).max().unwrap_or(0);
        let min_shard_keys = snapshots.iter().map(|s| s.key_count).min().unwrap_or(0);

        let avg = if snapshots.is_empty() {
            0.0
        } else {
            total_keys as f64 / snapshots.len() as f64
        };

        GlobalShardStats {
            total_shards: self.shards.len(),
            total_keys,
            total_read_ops,
            total_write_ops,
            total_slow_ops,
            avg_keys_per_shard: avg,
            max_shard_keys,
            min_shard_keys,
        }
    }

    /// Returns the number of shards.
    #[must_use]
    pub const fn num_shards(&self) -> usize {
        self.shards.len()
    }
}

impl GlobalShardStats {
    /// Returns the ratio between the most and least loaded shards.
    #[must_use]
    pub fn balance_ratio(&self) -> f64 {
        if self.min_shard_keys == 0 {
            return f64::INFINITY;
        }

        self.max_shard_keys as f64 / self.min_shard_keys as f64
    }

    /// Returns the percentage of slow operations.
    #[must_use]
    pub fn slow_ops_percentage(&self) -> f64 {
        let total_ops = self.total_read_ops + self.total_write_ops;

        if total_ops > 0 {
            (self.total_slow_ops as f64 / total_ops as f64) * 100.0
        } else {
            0.0
        }
    }
}

impl Default for ShardingConfig {
    /// Builds the default sharding configuration.
    fn default() -> Self {
        Self {
            num_shards: num_cpus::get() * 2,
            enable_metrics: true,
            slow_operation_threshold_us: 1000, // 1 ms
        }
    }
}

impl<V: Clone> Clone for ShardedIndex<V> {
    /// Clones the index, including shard contents and metrics.
    fn clone(&self) -> Self {
        let shards = self
            .shards
            .iter()
            .map(|shard| {
                let data = shard.data.read().unwrap().clone();
                Shard {
                    data: RwLock::new(data),
                    metrics: shard.metrics.clone(),
                    id: shard.id,
                    slow_op_threshold_us: shard.slow_op_threshold_us,
                }
            })
            .collect();

        Self {
            shards,
            config: self.config.clone(),
            hasher_seed: self.hasher_seed,
        }
    }
}

impl Clone for ShardMetrics {
    /// Clones the current atomic metric values.
    fn clone(&self) -> Self {
        Self {
            key_count: AtomicU64::new(self.key_count.load(Ordering::Relaxed)),
            read_ops: AtomicU64::new(self.read_ops.load(Ordering::Relaxed)),
            write_ops: AtomicU64::new(self.write_ops.load(Ordering::Relaxed)),
            read_lock_wait_ns: AtomicU64::new(self.read_lock_wait_ns.load(Ordering::Relaxed)),
            write_lock_wait_ns: AtomicU64::new(self.write_lock_wait_ns.load(Ordering::Relaxed)),
            slow_ops: AtomicU64::new(self.slow_ops.load(Ordering::Relaxed)),
            last_updated: AtomicU64::new(self.last_updated.load(Ordering::Relaxed)),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sharding_consistency() {
        let config = ShardingConfig {
            num_shards: 4,
            enable_metrics: false,
            slow_operation_threshold_us: 1000,
        };
        let index = ShardedIndex::<Vec<u8>>::new(config);
        let key = b"test_key";
        let shard1 = index.shard_for_key(key);
        let shard2 = index.shard_for_key(key);

        assert_eq!(shard1, shard2);
    }

    #[test]
    fn test_key_distribution() {
        let config = ShardingConfig {
            num_shards: 4,
            enable_metrics: false,
            slow_operation_threshold_us: 1000,
        };
        let index = ShardedIndex::<Vec<u8>>::new(config);
        let mut shard_counts = vec![0; 4];

        for i in 0..1000 {
            let key = format!("key_{i}");
            let shard_id = index.shard_for_key(key.as_bytes());

            shard_counts[shard_id] += 1;
        }

        for count in shard_counts {
            assert!((200..300).contains(&count), "Uneven distribution: {count}");
        }
    }

    #[test]
    fn test_shard_metrics() {
        let config = ShardingConfig {
            num_shards: 2,
            enable_metrics: true,
            slow_operation_threshold_us: 1000,
        };
        let index = ShardedIndex::<Vec<u8>>::new(config);
        let shard = &index.shards[0];

        shard.read(|_data| {
            // Simulate work.
            std::thread::sleep(Duration::from_micros(100));
        });
        shard.write(|_data| {
            // Simulate work.
            std::thread::sleep(Duration::from_micros(100));
        });

        let metrics = shard.metrics.as_ref().unwrap().snapshot();

        assert_eq!(metrics.read_op, 1);
        assert_eq!(metrics.write_op, 1);
        assert!(metrics.avg_read_lock_wait_us > 0.0);
        assert!(metrics.avg_write_lock_wait_us > 0.0);
    }

    #[test]
    fn test_key_grouping() {
        let config = ShardingConfig {
            num_shards: 3,
            enable_metrics: false,
            slow_operation_threshold_us: 1000,
        };
        let index = ShardedIndex::<Vec<u8>>::new(config);
        // mset
        let entries = vec![
            (b"key1".to_vec(), b"v1".to_vec()),
            (b"key2".to_vec(), b"v2".to_vec()),
            (b"key3".to_vec(), b"v3".to_vec()),
        ];

        index.mset(entries);

        // mget
        let keys: Vec<&[u8]> = vec![b"key1", b"key2", b"key3"];
        let res = index.mget(&keys);

        assert_eq!(res.len(), 3);
        assert_eq!(res[0].as_deref(), Some(b"v1".as_ref()));
        assert_eq!(res[1].as_deref(), Some(b"v2".as_ref()));
        assert_eq!(res[2].as_deref(), Some(b"v3".as_ref()));
    }

    #[test]
    fn test_global_stats() {
        let config = ShardingConfig {
            num_shards: 2,
            enable_metrics: true,
            slow_operation_threshold_us: 1000,
        };
        let index = ShardedIndex::<Vec<u8>>::new(config);

        // Add keys to different shards through metrics.
        index.shards[0]
            .metrics
            .as_ref()
            .unwrap()
            .increment_key_count();
        index.shards[0]
            .metrics
            .as_ref()
            .unwrap()
            .increment_key_count();
        index.shards[1]
            .metrics
            .as_ref()
            .unwrap()
            .increment_key_count();

        let stats = index.global_stats();

        assert_eq!(stats.total_shards, 2);
        assert_eq!(stats.total_keys, 3);
        assert!((stats.avg_keys_per_shard - 1.5).abs() < f64::EPSILON);
        assert_eq!(stats.max_shard_keys, 2);
        assert_eq!(stats.min_shard_keys, 1);
        assert!((stats.balance_ratio() - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_remove_key() {
        let config = ShardingConfig::default();
        let index = ShardedIndex::<Vec<u8>>::new(config);

        // Insert a key.
        index.insert(b"foo", b"bar".to_vec());

        assert_eq!(index.get(b"foo"), Some(b"bar".to_vec()));

        // Remove a key.
        let removed = index.remove(b"foo");

        assert!(removed);
        assert_eq!(index.get(b"foo"), None);
        assert!(!index.remove(b"foo"));
    }

    #[test]
    fn test_edge_cases() {
        let config = ShardingConfig::default();
        let index = ShardedIndex::<Vec<u8>>::new(config);

        // Empty key.
        index.insert(b"", b"empty".to_vec());

        assert_eq!(index.get(b""), Some(b"empty".to_vec()));

        // Very long key (10 KB).
        let long_key = vec![b'x'; 10_000];

        index.insert(&long_key, b"big".to_vec());

        assert_eq!(index.get(&long_key), Some(b"big".to_vec()));

        // mset/mget with an empty list.
        index.mset(vec![]);

        let res = index.mget(&[]);

        assert_eq!(res.len(), 0);
    }

    #[test]
    fn test_slow_ops_tracking() {
        let mut config = ShardingConfig {
            enable_metrics: true,
            slow_operation_threshold_us: 10, // 10 µs
            ..Default::default()
        };

        config.enable_metrics = true;
        config.slow_operation_threshold_us = 10; // 10 µs

        let index = ShardedIndex::<Vec<u8>>::new(config);
        let shard = &index.shards[0];

        // Perform a (slow) write.
        shard.write(|_map| {
            std::thread::sleep(Duration::from_micros(50));
        });

        let metrics = shard.metrics.as_ref().unwrap().snapshot();

        assert_eq!(metrics.slow_ops, 1, "at least one slow op must be recorded");
    }

    #[test]
    fn test_concurrent_access() {
        use std::{sync::Arc, thread};

        let config = ShardingConfig::default();
        let index = Arc::new(ShardedIndex::<u64>::new(config));
        let mut handles = vec![];

        // 4 threads, each writing 1000 keys.
        for t in 0..4 {
            let idx = Arc::clone(&index);

            handles.push(thread::spawn(move || {
                for i in 0..1000 {
                    let key = format!("k{t}_{i}");

                    idx.insert(key.as_bytes(), u64::try_from(i).unwrap());
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        // Verify that all keys are present.
        for t in 0..4 {
            for i in 0_u64..1000 {
                let key = format!("k{t}_{i}");
                let val = index.get(key.as_bytes());

                assert_eq!(val, Some(i));
            }
        }

        let stats = index.global_stats();

        assert_eq!(stats.total_keys, 4000);
    }

    #[test]
    fn mget_handles_duplicates_and_order() {
        let cfg = ShardingConfig::default();
        let idx = ShardedIndex::<Vec<u8>>::new(cfg);

        idx.insert(b"dupe", b"x".to_vec());

        let keys: Vec<&[u8]> = vec![b"dupe", b"other", b"dupe"];
        let res = idx.mget(&keys);

        assert_eq!(res[0].as_deref(), Some(b"x".as_ref()));
        assert_eq!(res[2].as_deref(), Some(b"x".as_ref()));
    }

    #[test]
    fn last_updated_monotonic() {
        let cfg = ShardingConfig::default();
        let idx = ShardedIndex::<Vec<u8>>::new(cfg);
        let shard = &idx.shards[0];
        let start_ts = shard
            .metrics
            .as_ref()
            .unwrap()
            .last_updated
            .load(Ordering::Relaxed);

        shard.read(|_| {});

        let mid_ts = shard
            .metrics
            .as_ref()
            .unwrap()
            .last_updated
            .load(Ordering::Relaxed);

        assert!(mid_ts >= start_ts);

        std::thread::sleep(std::time::Duration::from_micros(10));
        shard.write(|_| {});

        let end_ts = shard
            .metrics
            .as_ref()
            .unwrap()
            .last_updated
            .load(Ordering::Relaxed);

        assert!(end_ts >= mid_ts);
    }

    #[test]
    fn metrics_match_map_len_after_concurrent_ops() {
        use std::{sync::Arc, thread};

        let cfg = ShardingConfig {
            num_shards: 4,
            enable_metrics: true,
            ..Default::default()
        };
        let idx = Arc::new(ShardedIndex::<u64>::new(cfg));
        let mut handles = vec![];

        for t in 0..8 {
            let idx = Arc::clone(&idx);

            handles.push(thread::spawn(move || {
                for i in 0_u64..1000 {
                    let k = format!("k{t}_{i}");

                    idx.insert(k.as_bytes(), i);
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let mut real = 0u64;

        for shard in &idx.shards {
            let map_len = shard.data.read().unwrap().len() as u64;

            real += map_len;
        }

        let metrics_total: u64 = idx.collect_metrics().iter().map(|s| s.key_count).sum();

        assert_eq!(real, metrics_total);
    }
}
