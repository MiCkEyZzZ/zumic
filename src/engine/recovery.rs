//! AOF/snapshot recovery orchestration.
//!
//! [`RecoveryManager`] restores a [`ShardedIndex`] from an AOF log and,
//! optionally, the latest compaction snapshot. Recovery statistics and
//! throughput metrics are exposed through [`RecoveryStats`] and
//! [`RecoveryMetrics`].

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    engine::compaction::{CompactionConfig, CompactionManager, RecoveryStrategy, SnapshotInfo},
    AofLog, ShardedIndex, StoreError, StoreResult,
};

/// Coordinates AOF and snapshot recovery for a sharded index.
pub struct RecoveryManager {
    /// Path to the AOF file.
    aof_path: PathBuf,

    /// Optional compaction manager.
    compaction_manager: Option<CompactionManager>,

    /// Recovery strategy.
    recovery_strategy: RecoveryStrategy,

    /// Time of the last recovery, in Unix seconds.
    last_recovery_time: AtomicU64,

    /// Number of keys restored during the last run.
    keys_recovered: AtomicUsize,

    /// Duration of the last recovery, in nanoseconds.
    recovery_duration_ns: AtomicU64,
}

/// Statistics collected during a recovery run.
#[derive(Debug, Default, Clone)]
pub struct RecoveryStats {
    /// Strategy used, for example `aof_only` or `snapshot_plus_aof`.
    pub strategy_used: String,

    /// Whether a snapshot was used.
    pub snapshot_used: bool,

    /// Size of the snapshot file in bytes.
    pub snapshot_size_bytes: u64,

    /// Snapshot creation time, in Unix seconds.
    pub snapshot_timestamp: u64,

    /// Size of the AOF file in bytes.
    pub aof_size_bytes: u64,

    /// Total recovery duration in milliseconds.
    pub total_duration_ms: u64,

    /// Number of AOF operations replayed.
    pub operations_replayed: usize,

    /// Final number of loaded keys.
    pub keys_loaded: usize,

    /// Number of keys added during recovery.
    pub keys_added: usize,

    /// Number of updated keys.
    pub keys_updated: usize,

    /// Number of deleted keys.
    pub keys_deleted: usize,
}

/// Recovery performance metrics.
#[derive(Debug, Clone)]
pub struct RecoveryMetrics {
    /// Time of the last recovery, in Unix seconds.
    pub last_recovery_time: u64,

    /// Number of keys restored during the last recovery.
    pub keys_recovered: usize,

    /// Duration of the last recovery, in nanoseconds.
    pub recovery_duration_ns: u64,
}

impl RecoveryManager {
    /// Creates a new recovery manager.
    #[must_use]
    pub fn new(
        aof_path: PathBuf,
        _compaction_config: Option<CompactionConfig>,
        recovery_strategy: RecoveryStrategy,
    ) -> Self {
        Self {
            aof_path,
            compaction_manager: None,
            recovery_strategy,
            last_recovery_time: AtomicU64::new(0),
            keys_recovered: AtomicUsize::new(0),
            recovery_duration_ns: AtomicU64::new(0),
        }
    }

    /// Initializes the manager with a sharded index and compaction config.
    ///
    /// # Errors
    ///
    /// - Returns an error if the compaction manager cannot be created or
    ///   started.
    pub fn initialize(
        &mut self,
        index: Arc<ShardedIndex<Vec<u8>>>,
        compaction_config: CompactionConfig,
    ) -> StoreResult<()> {
        let mut manager = CompactionManager::new(self.aof_path.clone(), compaction_config, index)?;

        manager.start()?;
        self.compaction_manager = Some(manager);

        Ok(())
    }

    /// Restores data according to the configured strategy.
    ///
    /// # Errors
    ///
    /// - Returns an error if replaying the AOF or loading a snapshot fails.
    ///
    /// # Panics
    ///
    /// Panics if the system clock is earlier than the Unix epoch.
    pub fn recover(
        &self,
        index: &ShardedIndex<Vec<u8>>,
    ) -> StoreResult<RecoveryStats> {
        let start_time = Instant::now();

        // Obtain stats from the selected strategy.
        let stats = match self.recovery_strategy {
            RecoveryStrategy::AofOnly => self.recover_from_aof_only(index)?,
            RecoveryStrategy::SnapshotPlusIncremental => {
                self.recover_from_snapshot_plus_aof(index)?
            }
            RecoveryStrategy::Auto => {
                // Try snapshot + AOF first, fallback to AOF only
                self.recover_from_snapshot_plus_aof(index)
                    .or_else(|_| self.recover_from_aof_only(index))?
            }
        };

        let duration = start_time.elapsed();
        let mut stats = stats;
        stats.total_duration_ms = duration.as_millis() as u64;

        // Update metrics.
        self.last_recovery_time.store(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs(),
            Ordering::Relaxed,
        );
        self.keys_recovered
            .store(stats.keys_loaded, Ordering::Relaxed);
        self.recovery_duration_ns
            .store(duration.as_nanos() as u64, Ordering::Relaxed);

        Ok(stats)
    }

    /// Restores the index from the AOF file only.
    fn recover_from_aof_only(
        &self,
        index: &ShardedIndex<Vec<u8>>,
    ) -> StoreResult<RecoveryStats> {
        let mut stats = RecoveryStats {
            strategy_used: "aof_only".to_string(),
            ..Default::default()
        };

        if !self.aof_path.exists() {
            return Ok(stats);
        }

        let file_size = std::fs::metadata(&self.aof_path).map_or(0, |m| m.len());

        stats.aof_size_bytes = file_size;

        // Create a temporary AOF log for replay.
        let mut aof_log = AofLog::open(
            &self.aof_path,
            super::SyncPolicy::No,
            super::CorruptionPolicy::Log,
        )?;

        aof_log
            .replay(|op, key, val| {
                let shard = index.get_shard(&key);

                shard.write(|data| match op {
                    super::AofOp::Set => {
                        if let Some(value) = val {
                            let was_new = !data.contains_key(&key);
                            data.insert(key.clone(), value);

                            stats.keys_loaded += 1;
                            if was_new {
                                stats.keys_added += 1;
                                if let Some(ref metrics) = shard.metrics {
                                    metrics.increment_key_count();
                                }
                            } else {
                                stats.keys_updated += 1;
                            }
                        }
                    }
                    super::AofOp::Del => {
                        if data.remove(&key).is_some() {
                            stats.keys_deleted += 1;
                            if let Some(ref metrics) = shard.metrics {
                                metrics.decrement_key_count();
                            }
                        }
                    }
                });

                stats.operations_replayed += 1;
            })
            .map_err(StoreError::Io)?;

        Ok(stats)
    }

    /// Restores from a snapshot followed by the incremental AOF.
    fn recover_from_snapshot_plus_aof(
        &self,
        index: &ShardedIndex<Vec<u8>>,
    ) -> StoreResult<RecoveryStats> {
        let mut stats = RecoveryStats {
            strategy_used: "snapshot_plus_aof".to_string(),
            ..Default::default()
        };

        // Find and load the latest snapshot.
        if let Some(ref manager) = self.compaction_manager {
            if let Some(snapshot_info) = manager.find_latest_snapshot()? {
                stats.snapshot_used = true;
                stats.snapshot_size_bytes = snapshot_info.file_size;
                stats.snapshot_timestamp = snapshot_info.timestamp;

                let loaded_keys = manager.load_snapshot(&snapshot_info.path)?;
                stats.keys_loaded = loaded_keys;
                stats.keys_added = loaded_keys;
            }
        }

        // Replay AOF operations recorded after the snapshot.
        if self.aof_path.exists() {
            let aof_stats = self.recover_from_aof_only(index)?;

            // Merge statistics; AOF replay may overwrite snapshot data.
            stats.aof_size_bytes = aof_stats.aof_size_bytes;
            stats.operations_replayed = aof_stats.operations_replayed;

            // Stepwise counts are discarded in favor of final counts.
            stats.keys_loaded = aof_stats.keys_loaded;
            stats.keys_added = aof_stats.keys_added;
            stats.keys_updated = aof_stats.keys_updated;
            stats.keys_deleted = aof_stats.keys_deleted;
        }

        Ok(stats)
    }

    /// Returns the compaction manager, if initialized.
    pub const fn compaction_manager(&self) -> Option<&CompactionManager> {
        self.compaction_manager.as_ref()
    }

    /// Returns the mutable compaction manager, if initialized.
    pub const fn compaction_manager_mut(&mut self) -> Option<&mut CompactionManager> {
        self.compaction_manager.as_mut()
    }

    /// Triggers a manual compaction through the manager.
    ///
    /// # Errors
    ///
    /// - Returns an error if the compaction manager is not initialized.
    pub fn trigger_compaction(&self) -> StoreResult<()> {
        if let Some(ref manager) = self.compaction_manager {
            manager.trigger_compaction();
            Ok(())
        } else {
            Err(StoreError::InvalidOperation(
                "Compaction manager not initialized".to_string(),
            ))
        }
    }

    /// Creates a snapshot manually.
    ///
    /// # Errors
    ///
    /// - Returns an error if the compaction manager is not initialized or
    ///   snapshot creation fails.
    pub fn create_snapshot(&self) -> StoreResult<SnapshotInfo> {
        if let Some(ref manager) = self.compaction_manager {
            manager.create_snapshot()
        } else {
            Err(StoreError::InvalidOperation(
                "Compaction manager not initialized".to_string(),
            ))
        }
    }

    /// Returns the current recovery metrics.
    pub fn recovery_metrics(&self) -> RecoveryMetrics {
        RecoveryMetrics {
            last_recovery_time: self.last_recovery_time.load(Ordering::Relaxed),
            keys_recovered: self.keys_recovered.load(Ordering::Relaxed),
            recovery_duration_ns: self.recovery_duration_ns.load(Ordering::Relaxed),
        }
    }

    /// Shuts down the recovery manager cleanly.
    ///
    /// # Errors
    ///
    /// - Returns an error if the compaction manager fails to shut down.
    pub fn shutdown(&mut self) -> StoreResult<()> {
        if let Some(ref mut manager) = self.compaction_manager {
            manager.shutdown()?;
        }
        Ok(())
    }
}

impl RecoveryStats {
    /// Returns the key recovery rate in keys per second.
    #[must_use]
    pub fn recovery_rate_keys_per_sec(&self) -> f64 {
        if self.total_duration_ms == 0 {
            0.0
        } else {
            (self.keys_loaded as f64 * 1000.0) / self.total_duration_ms as f64
        }
    }

    /// Returns the operation replay rate in operations per second.
    #[must_use]
    pub fn operation_rate_ops_per_sec(&self) -> f64 {
        if self.total_duration_ms == 0 {
            0.0
        } else {
            (self.operations_replayed as f64 * 1000.0) / self.total_duration_ms as f64
        }
    }

    /// Returns the total number of processed bytes.
    #[must_use]
    pub const fn total_bytes_processed(&self) -> u64 {
        self.snapshot_size_bytes + self.aof_size_bytes
    }

    /// Returns the data processing rate in megabytes per second.
    #[must_use]
    pub fn data_rate_mbps(&self) -> f64 {
        if self.total_duration_ms == 0 {
            0.0
        } else {
            let total_mb = self.total_bytes_processed() as f64 / (1024.0 + 1024.0);
            (total_mb * 1000.0) / self.total_duration_ms as f64
        }
    }
}

impl Drop for RecoveryManager {
    /// Shuts down the manager, ignoring errors.
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::*;
    use crate::{
        engine::{compaction::RecoveryStrategy, recovery::RecoveryManager, CorruptionPolicy},
        AofLog, ShardedIndex, ShardingConfig, SyncPolicy,
    };

    fn make_index() -> Arc<ShardedIndex<Vec<u8>>> {
        let cfg = ShardingConfig {
            num_shards: 4,
            enable_metrics: true,
            slow_operation_threshold_us: 1000,
        };
        Arc::new(ShardedIndex::new(cfg))
    }

    #[test]
    fn test_recover_from_aof_only_empty_file() {
        let dir = tempdir().unwrap();
        let aof_path = dir.path().join("appendonly.aof");
        // The file does not exist.
        let mgr = RecoveryManager::new(aof_path.clone(), None, RecoveryStrategy::AofOnly);
        let index = make_index();
        let stats = mgr.recover(&index).unwrap();

        assert_eq!(stats.strategy_used, "aof_only");
        assert_eq!(stats.keys_loaded, 0);
        assert_eq!(stats.operations_replayed, 0);
    }

    #[test]
    fn test_recover_from_aof_only_with_ops() {
        let dir = tempdir().unwrap();
        let aof_path = dir.path().join("appendonly.aof");

        // Create an AOF through the real `AofLog`.
        {
            let mut log =
                AofLog::open(&aof_path, SyncPolicy::Always, CorruptionPolicy::Log).unwrap();

            log.append_set(b"key", b"value").unwrap();
            log.append_del(b"key").unwrap();

            drop(log); // Close the file so everything is flushed.
        }

        let mgr = RecoveryManager::new(aof_path.clone(), None, RecoveryStrategy::AofOnly);
        let index = make_index();
        let stats = mgr.recover(&index).unwrap();

        assert_eq!(stats.strategy_used, "aof_only");
        assert!(stats.operations_replayed >= 2);
        assert!(stats.keys_added >= 1);
        assert!(stats.keys_deleted >= 1);
    }

    #[test]
    fn test_recovery_metrics_updates() {
        let dir = tempdir().unwrap();
        let aof_path = dir.path().join("appendonly.aof");

        // Create a valid binary AOF through `AofLog`.
        {
            let mut log =
                AofLog::open(&aof_path, SyncPolicy::Always, CorruptionPolicy::Log).unwrap();

            log.append_set(b"key", b"value").unwrap();

            // `append_del` can be added if needed.
            drop(log); // Ensure flush and close.
        }

        let mgr = RecoveryManager::new(aof_path.clone(), None, RecoveryStrategy::AofOnly);
        let index = make_index();
        let stats = mgr.recover(&index).unwrap();
        let metrics = mgr.recovery_metrics();

        assert!(metrics.last_recovery_time > 0);
        assert_eq!(metrics.keys_recovered, stats.keys_loaded);
        assert!(metrics.recovery_duration_ns > 0);
    }

    #[test]
    fn test_trigger_compaction_without_init() {
        let dir = tempdir().unwrap();
        let aof_path = dir.path().join("appendonly.aof");
        let mgr = RecoveryManager::new(aof_path, None, RecoveryStrategy::AofOnly);
        let res = mgr.trigger_compaction();

        assert!(matches!(res, Err(StoreError::InvalidOperation(_))));
    }

    #[test]
    fn test_create_snapshot_without_init() {
        let dir = tempdir().unwrap();
        let aof_path = dir.path().join("appendonly.aof");
        let mgr = RecoveryManager::new(aof_path, None, RecoveryStrategy::AofOnly);
        let res = mgr.create_snapshot();

        assert!(matches!(res, Err(StoreError::InvalidOperation(_))));
    }

    #[test]
    fn test_recovery_rate_keys_per_sec() {
        let stats = RecoveryStats {
            keys_loaded: 100,
            total_duration_ms: 2000, // Adjust other fields as needed.
            ..Default::default()
        };
        let rate = stats.recovery_rate_keys_per_sec();

        assert!((rate - 50.0).abs() < f64::EPSILON);
    }
}
