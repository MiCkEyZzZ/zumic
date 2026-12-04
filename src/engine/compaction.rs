//! AOF compaction and snapshot management.
//!
//! Provides [`CompactionManager`] for background or manual AOF compaction
//! and snapshot creation/loading, backed by [`CompactionConfig`] and
//! [`CompactionMetrics`].

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
        Arc, Condvar, Mutex, RwLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use tempfile::NamedTempFile;

use crate::{engine::AofOp, ShardedIndex, StoreError, StoreResult};

/// Recovery strategy from an AOF file.
#[derive(Debug, Clone)]
pub enum RecoveryStrategy {
    /// Replay only the AOF from the beginning.
    AofOnly,

    /// Load the latest snapshot and replay the incremental AOF.
    SnapshotPlusIncremental,

    /// Automatically choose a strategy based on the available data.
    Auto,
}

/// Configuration for AOF compaction and snapshot creation.
#[derive(Debug, Clone)]
pub struct CompactionConfig {
    /// Enable background compaction.
    pub auto_compaction_enabled: bool,

    /// Interval between compaction checks in seconds.
    pub compaction_check_interval: u64,

    /// Minimum AOF file size threshold to start compaction (in bytes).
    pub min_file_size_threshold: u64,

    /// Maximum AOF file size that triggers compaction (in bytes).
    pub max_file_size_threshold: u64,

    /// Minimum number of operations to trigger compaction.
    pub min_ops_threshold: usize,

    /// Maximum time since the last compaction (in seconds).
    pub max_time_threshold: u64,

    /// Enable snapshot creation during compaction.
    pub enable_snapshots: bool,

    /// Snapshot directory path.
    pub snapshot_dir: PathBuf,

    /// Number of snapshots to retain.
    pub snapshot_retention_count: usize,

    /// Snapshot compression level (0-9, 0 = no compression).
    pub snapshot_compression: u8,
}

/// Metrics for compaction and snapshot state.
#[derive(Debug, Default, Clone)]
pub struct CompactionMetrics {
    /// Total number of compactions performed.
    pub compactions_total: usize,

    /// Number of failed compactions.
    pub compactions_failed: usize,

    /// Total time spent on compactions (ns).
    pub compaction_total_ns: u64,

    /// Time of the last compaction (seconds since the Unix epoch).
    pub last_compaction_time: u64,

    /// Number of snapshots created.
    pub snapshots_created: usize,

    /// Total time spent on snapshots (ns).
    pub snapshot_total_ns: u64,

    /// Average file size reduction factor (0.0-1.0).
    pub avg_size_reduction: f64,

    /// Current AOF file size.
    pub current_aof_size: u64,

    /// Size of the last snapshot.
    pub last_snapshot_size: u64,
}

/// Information about a created snapshot.
#[derive(Debug, Clone)]
pub struct SnapshotInfo {
    /// Path of the snapshot file.
    pub path: PathBuf,

    /// Creation time (Unix time in seconds).
    pub timestamp: u64,

    /// Number of keys in the snapshot.
    pub key_count: usize,

    /// File size in bytes.
    pub file_size: u64,

    /// Checksum of the snapshot data.
    pub checksum: u64,
}

/// Manager for handling AOF compaction and snapshot management.
pub struct CompactionManager {
    /// Path to the AOF file.
    aof_path: PathBuf,

    /// Compaction configuration.
    #[allow(dead_code)]
    config: CompactionConfig,

    /// Reference to the sharded index for accessing data.
    index: Arc<ShardedIndex<Vec<u8>>>,

    /// Handle of the compaction thread.
    compaction_handle: Option<JoinHandle<()>>,

    /// Channel used to stop the compaction thread.
    stop_tx: Option<Sender<()>>,

    /// Metrics.
    metrics: Arc<RwLock<CompactionMetrics>>,

    /// Manual compaction trigger.
    manual_trigger: Arc<(Mutex<bool>, Condvar)>,

    /// Shutdown flag.
    shutdown: Arc<AtomicBool>,
}

impl CompactionManager {
    /// Creates a new compaction manager.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the snapshot directory cannot be created.
    pub fn new(
        aof_path: PathBuf,
        config: CompactionConfig,
        index: Arc<ShardedIndex<Vec<u8>>>,
    ) -> StoreResult<Self> {
        if config.enable_snapshots {
            fs::create_dir_all(&config.snapshot_dir).map_err(StoreError::Io)?;
        }

        let manager = CompactionManager {
            aof_path,
            config,
            index,
            compaction_handle: None,
            stop_tx: None,
            metrics: Arc::new(RwLock::new(CompactionMetrics::default())),
            manual_trigger: Arc::new((Mutex::new(false), Condvar::new())),
            shutdown: Arc::new(AtomicBool::new(false)),
        };

        Ok(manager)
    }

    /// Starts the background compaction thread, if auto-compaction is
    /// enabled.
    ///
    /// # Errors
    ///
    /// Returns a store error if the worker thread cannot be started.
    pub fn start(&mut self) -> StoreResult<()> {
        if !self.config.auto_compaction_enabled {
            return Ok(());
        }

        let (tx, rx) = mpsc::channel();

        let aof_path = self.aof_path.clone();
        let config = self.config.clone();
        let index = Arc::clone(&self.index);
        let metrics = Arc::clone(&self.metrics);
        let manual_trigger = Arc::clone(&self.manual_trigger);
        let shutdown = Arc::clone(&self.shutdown);

        let handle = thread::Builder::new()
            .spawn(move || {
                Self::compaction_worker(
                    aof_path,
                    config,
                    index,
                    metrics,
                    manual_trigger,
                    shutdown,
                    rx,
                );
            })
            .map_err(StoreError::Io)?;

        self.stop_tx = Some(tx);
        self.compaction_handle = Some(handle);

        Ok(())
    }

    /// Manually triggers an immediate compaction.
    ///
    /// Notifies the background compaction worker that a compaction should be
    /// performed as soon as possible.
    ///
    /// # Panics
    ///
    /// Panics if the manual trigger mutex has been poisoned.
    pub fn trigger_compaction(&self) {
        let (lock, cvar) = &*self.manual_trigger;
        let mut triggered = lock.lock().unwrap();

        *triggered = true;

        cvar.notify_one();
    }

    /// Returns the current compaction metrics.
    ///
    /// # Panics
    ///
    /// Panics if the metrics read lock has been poisoned.
    #[must_use]
    pub fn metrics(&self) -> CompactionMetrics {
        self.metrics.read().unwrap().clone()
    }

    /// Creates a snapshot of the current database state.
    ///
    /// # Errors
    ///
    /// Returns a store error if the snapshot cannot be written, persisted, or
    /// if old snapshots cannot be cleaned up.
    ///
    /// # Panics
    ///
    /// Panics if the system clock is earlier than `UNIX_EPOCH` or if the
    /// metrics write lock has been poisoned.
    pub fn create_snapshot(&self) -> StoreResult<SnapshotInfo> {
        let start_time = Instant::now();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let snapshot_name = format!("snapshot_{timestamp}.db");
        let snapshot_path = self.config.snapshot_dir.join(snapshot_name);

        // Collect all shard data into memory.
        let mut all_data = HashMap::new();
        let mut total_keys = 0usize;

        for shard in self.index.all_shards() {
            shard.read(|data| {
                for (key, value) in data {
                    all_data.insert(key.clone(), value.clone());
                    total_keys += 1;
                }
            });
        }

        // Create a temporary snapshot file.
        let mut temp_file =
            NamedTempFile::new_in(&self.config.snapshot_dir).map_err(StoreError::Io)?;

        // Write the snapshot magic header.
        temp_file.write_all(b"SNAP")?;

        // Write metadata: timestamp and key count.
        Self::write_u64(&mut temp_file, timestamp)?;
        Self::write_u64(&mut temp_file, total_keys as u64)?;

        // Write snapshot entries.
        let mut checksum = 0u64;

        for (key, value) in &all_data {
            Self::write_u32(&mut temp_file, key.len() as u32)?;
            temp_file.write_all(key)?;
            Self::write_u32(&mut temp_file, value.len() as u32)?;
            temp_file.write_all(value)?;

            // Accumulate a simple checksum.
            checksum = checksum.wrapping_add(key.len() as u64);
            checksum = checksum.wrapping_add(value.len() as u64);
        }

        temp_file.flush()?;

        // Synchronize the file contents to disk before persisting.
        temp_file.as_file_mut().sync_all().map_err(StoreError::Io)?;

        let file_size = temp_file.as_file().metadata()?.len();

        // Atomically move the temporary file to its final location.
        temp_file
            .persist(&snapshot_path)
            .map_err(|e| StoreError::Io(e.error))?;

        let snapshot_info = SnapshotInfo {
            path: snapshot_path,
            timestamp,
            key_count: total_keys,
            file_size,
            checksum,
        };

        // Update snapshot metrics.
        {
            let mut metrics = self.metrics.write().unwrap();

            metrics.snapshots_created += 1;
            metrics.snapshot_total_ns += start_time.elapsed().as_nanos() as u64;
            metrics.last_snapshot_size = file_size;
        }

        // Remove old snapshots according to the retention policy.
        self.cleanup_old_snapshots()?;

        Ok(snapshot_info)
    }

    /// Loads the state from the given snapshot.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the snapshot cannot be opened or read.
    pub fn load_snapshot(
        &self,
        snapshot_path: &Path,
    ) -> StoreResult<usize> {
        let mut file = File::open(snapshot_path).map_err(StoreError::Io)?;
        // Прочитать и проверить магическую подпись
        let mut magic = [0u8; 4];

        file.read_exact(&mut magic).map_err(StoreError::Io)?;

        if &magic != b"SNAP" {
            return Err(StoreError::InvalidData(
                "Invalid snapshot magic".to_string(),
            ));
        }

        // Прочитать метаданные
        let _timestamp = Self::read_u64(&mut file)?;
        let key_count = Self::read_u64(&mut file)? as usize;
        let mut loaded_count = 0usize;

        // Прочитать записи
        for _ in 0..key_count {
            let key_len = Self::read_u32(&mut file)? as usize;
            let mut key = vec![0u8; key_len];

            file.read_exact(&mut key).map_err(StoreError::Io)?;

            let value_len = Self::read_u32(&mut file)? as usize;
            let mut value = vec![0u8; value_len];

            file.read_exact(&mut value).map_err(StoreError::Io)?;

            // Вставить в соответствующий шард
            let shard = self.index.get_shard(&key);

            shard.write(|data| {
                let was_new = !data.contains_key(&key);

                data.insert(key, value);

                if was_new {
                    if let Some(ref metrics) = shard.metrics {
                        metrics.increment_key_count();
                    }
                }
            });
            loaded_count += 1;
        }

        Ok(loaded_count)
    }

    /// Finds the latest created snapshot.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the snapshot directory cannot be read.
    pub fn find_latest_snapshot(&self) -> StoreResult<Option<SnapshotInfo>> {
        if !self.config.enable_snapshots {
            return Ok(None);
        }

        let snapshot_dir = &self.config.snapshot_dir;

        if !snapshot_dir.exists() {
            return Ok(None);
        }

        let mut snapshots = Vec::new();

        for entry in fs::read_dir(snapshot_dir).map_err(StoreError::Io)? {
            let entry = entry.map_err(StoreError::Io)?;
            let path = entry.path();

            if path.extension().is_some_and(|ext| ext == "db") {
                if let Some(info) = self.parse_snapshot_info(&path)? {
                    snapshots.push(info);
                }
            }
        }

        snapshots.sort_by_key(|s| s.timestamp);

        Ok(snapshots.into_iter().last())
    }

    #[allow(clippy::unnecessary_wraps)]
    /// Gracefully shuts down the compaction manager.
    ///
    /// # Errors
    ///
    /// - Returns a store error if shutdown fails.
    pub fn shutdown(&mut self) -> StoreResult<()> {
        self.shutdown.store(true, Ordering::Relaxed);

        // Останавливаем поток компакции
        if let Some(tx) = self.stop_tx.take() {
            let _ = tx.send(());
        }

        if let Some(handle) = self.compaction_handle.take() {
            if let Err(e) = handle.join() {
                eprintln!("Failed to join compaction thread: {e:?}");
            }
        }

        Ok(())
    }

    #[allow(clippy::unused_self)]
    /// Reads snapshot metadata from a snapshot file.
    fn parse_snapshot_info(
        &self,
        path: &Path,
    ) -> StoreResult<Option<SnapshotInfo>> {
        let Ok(file) = File::open(path) else {
            return Ok(None);
        };

        let metadata = file.metadata().map_err(StoreError::Io)?;
        let file_size = metadata.len();
        // Извлечь timestamp из имени файла
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        let timestamp = stem
            .strip_prefix("snapshot_")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);

        Ok(Some(SnapshotInfo {
            path: path.to_path_buf(),
            timestamp,
            key_count: 0, // Для точного значения нужно читать файл; можно доработать
            file_size,
            checksum: 0,
        }))
    }

    #[allow(clippy::needless_pass_by_value)]
    /// Background worker that periodically checks whether compaction is
    /// needed and triggers it when necessary.
    fn compaction_worker(
        aof_path: PathBuf,
        config: CompactionConfig,
        index: Arc<ShardedIndex<Vec<u8>>>,
        metrics: Arc<RwLock<CompactionMetrics>>,
        manual_trigger: Arc<(Mutex<bool>, Condvar)>,
        shutdown: Arc<AtomicBool>,
        stop_rx: Receiver<()>,
    ) {
        let (lock, cvar) = &*manual_trigger;

        loop {
            // Проверяем флаг завершения
            if shutdown.load(Ordering::Relaxed) {
                break;
            }

            // Ждём триггер или таймаут
            let mut triggered = lock.lock().unwrap();
            let wait_result = cvar
                .wait_timeout(
                    triggered,
                    Duration::from_secs(config.compaction_check_interval),
                )
                .unwrap();

            triggered = wait_result.0;

            let timed_out = wait_result.1.timed_out();

            // Проверяем сигнал на стоп
            if stop_rx.try_recv().is_ok() {
                break;
            }

            let should_compact =
                *triggered || (timed_out && Self::should_compact(&aof_path, &config, &metrics));

            if should_compact {
                *triggered = false;

                drop(triggered);

                if let Err(e) = Self::perform_compaction(&aof_path, &config, &index, &metrics) {
                    eprintln!("Compaction failed: {e:?}");

                    let mut m = metrics.write().unwrap();

                    m.compactions_failed += 1;
                }
            }
        }
    }

    /// Checks whether compaction should be triggered under the current
    /// conditions.
    fn should_compact(
        aof_path: &Path,
        config: &CompactionConfig,
        metrics: &RwLock<CompactionMetrics>,
    ) -> bool {
        let file_size = fs::metadata(aof_path).map_or(0, |metadata| metadata.len());
        let metrics_guard = metrics.read().unwrap();
        let last_compaction = metrics_guard.last_compaction_time;
        let current_time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();

        drop(metrics_guard);

        // Check size-based triggers.
        if file_size >= config.max_file_size_threshold {
            return true;
        }

        if file_size >= config.min_file_size_threshold {
            // Check the time-based trigger.
            if current_time.saturating_sub(last_compaction) >= config.max_time_threshold {
                return true;
            }
        }

        false
    }

    /// Performs compaction by creating a new compact AOF file with the
    /// current data.
    fn perform_compaction(
        aof_path: &Path,
        _config: &CompactionConfig,
        index: &ShardedIndex<Vec<u8>>,
        metrics: &RwLock<CompactionMetrics>,
    ) -> StoreResult<()> {
        let start_time = Instant::now();

        // Get the file size before compaction.
        let old_size = fs::metadata(aof_path).map_or(0, |m| m.len());

        // Collect all current data from the shards into memory.
        let mut live_data = HashMap::new();

        for shard in index.all_shards() {
            shard.read(|data| {
                for (key, value) in data {
                    live_data.insert(key.clone(), value.clone());
                }
            });
        }

        // Create a new AOF file containing only the current data.
        let mut temp_aof =
            NamedTempFile::new_in(aof_path.parent().unwrap_or_else(|| Path::new(".")))
                .map_err(StoreError::Io)?;

        // Write the magic signature.
        temp_aof.write_all(b"AOF1")?;

        // Write all current entries as SET operations.
        for (key, value) in &live_data {
            temp_aof.write_all(&[AofOp::Set as u8])?;
            Self::write_u32(&mut temp_aof, key.len() as u32)?;
            temp_aof.write_all(key)?;
            Self::write_u32(&mut temp_aof, value.len() as u32)?;
            temp_aof.write_all(value)?;
        }

        temp_aof.flush()?;

        // Synchronize the file before replacing the original.
        temp_aof.as_file_mut().sync_all().map_err(StoreError::Io)?;

        // Atomically replace the AOF file.
        temp_aof
            .persist(aof_path)
            .map_err(|e| StoreError::Io(e.error))?;

        // Get the new file size.
        let new_size = fs::metadata(aof_path).map_or(0, |m| m.len());

        // Update compaction metrics.
        {
            let mut m = metrics.write().unwrap();

            m.compactions_total += 1;
            m.compaction_total_ns += start_time.elapsed().as_nanos() as u64;
            m.last_compaction_time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_secs();
            m.current_aof_size = new_size;

            // Update the average size reduction factor.
            if old_size > 0 {
                let reduction = 1.0 - (new_size as f64 / old_size as f64);
                let total_compactions = m.compactions_total as f64;

                m.avg_size_reduction = (m.avg_size_reduction * (total_compactions - 1.0)
                    + reduction)
                    / total_compactions;
            }
        }

        Ok(())
    }

    /// Removes old snapshots according to the retention policy.
    fn cleanup_old_snapshots(&self) -> StoreResult<()> {
        if !self.config.enable_snapshots {
            return Ok(());
        }

        let snapshot_dir = &self.config.snapshot_dir;
        let mut snapshots = Vec::new();

        for entry in fs::read_dir(snapshot_dir).map_err(StoreError::Io)? {
            let entry = entry.map_err(StoreError::Io)?;
            let path = entry.path();

            if path.extension().is_some_and(|ext| ext == "db") {
                if let Some(info) = self.parse_snapshot_info(&path)? {
                    snapshots.push(info);
                }
            }
        }

        // Sort by timestamp, keeping the newest snapshots first.
        snapshots.sort_by_key(|s| std::cmp::Reverse(s.timestamp));

        // Remove snapshots exceeding the retention limit.
        for snapshot in snapshots
            .into_iter()
            .skip(self.config.snapshot_retention_count)
        {
            if let Err(e) = fs::remove_file(&snapshot.path) {
                eprintln!(
                    "Failed to remove old snapshot {}: {}",
                    snapshot.path.display(),
                    e
                );
            }
        }

        Ok(())
    }

    /// Writes a 32-bit unsigned integer to the passed writer in big-endian
    /// format.
    fn write_u32<W: Write>(
        w: &mut W,
        v: u32,
    ) -> io::Result<()> {
        w.write_all(&v.to_be_bytes())
    }

    /// Writes a 64-bit unsigned integer to the passed writer in big-endian
    /// format.
    fn write_u64<W: Write>(
        w: &mut W,
        v: u64,
    ) -> io::Result<()> {
        w.write_all(&v.to_be_bytes())
    }

    /// Reads a 32-bit unsigned integer from the passed reader in big-endian
    /// format.
    fn read_u32<R: Read>(r: &mut R) -> StoreResult<u32> {
        let mut buf = [0u8; 4];

        r.read_exact(&mut buf).map_err(StoreError::Io)?;

        Ok(u32::from_be_bytes(buf))
    }

    /// Reads a 64-bit unsigned integer from the passed reader in big-endian
    /// format.
    fn read_u64<R: Read>(r: &mut R) -> StoreResult<u64> {
        let mut buf = [0u8; 8];

        r.read_exact(&mut buf).map_err(StoreError::Io)?;

        Ok(u64::from_be_bytes(buf))
    }
}

impl Default for CompactionConfig {
    /// Returns the default compaction configuration.
    fn default() -> Self {
        Self {
            auto_compaction_enabled: true,
            compaction_check_interval: 60,              // 1 мин
            min_file_size_threshold: 64 * 1024 * 1024,  // 64 МБ
            max_file_size_threshold: 256 * 1024 * 1024, // 256 МБ
            min_ops_threshold: 100_000,
            max_time_threshold: 3600, // 1 ч
            enable_snapshots: true,
            snapshot_dir: PathBuf::from("snapshots"),
            snapshot_retention_count: 3,
            snapshot_compression: 6,
        }
    }
}

impl Drop for CompactionManager {
    /// Shuts down the compaction manager on drop.
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{
        fs::File,
        sync::Arc,
        thread,
        time::{Duration, Instant},
    };

    use tempfile::tempdir;

    use super::*;

    #[test]
    fn test_create_and_load_snapshot() -> Result<(), StoreError> {
        let tmp = tempdir().unwrap();
        let snapshot_dir = tmp.path().join("snaps");

        fs::create_dir_all(&snapshot_dir).unwrap();

        let config = CompactionConfig {
            enable_snapshots: true,
            snapshot_dir: snapshot_dir.clone(),
            ..Default::default()
        };
        let aof_path = tmp.path().join("aof.bin");

        // создаём пустой файл AOF (compaction использует путь, но не требует
        // содержимого для snapshot)
        File::create(&aof_path).unwrap();

        let index1 = Arc::new(ShardedIndex::new(crate::ShardingConfig::default()));

        // Вставляем пару ключей
        index1.insert(b"key1", b"v1".to_vec());
        index1.insert(b"key2", b"v2".to_vec());

        // Создаём менеджера и делаем snapshot
        let mgr1 = CompactionManager::new(aof_path.clone(), config.clone(), Arc::clone(&index1))?;
        let snapshot = mgr1.create_snapshot()?;

        assert_eq!(snapshot.key_count, 2);

        // Новый индекс + менеджер для загрузки snapshot
        let index2 = Arc::new(ShardedIndex::new(crate::ShardingConfig::default()));
        let mgr2 = CompactionManager::new(aof_path.clone(), config.clone(), Arc::clone(&index2))?;
        let latest = mgr2.find_latest_snapshot()?.expect("snapshot must exist");
        let loaded = mgr2.load_snapshot(&latest.path)?;

        assert_eq!(loaded, 2);

        // Проверяем значения в index2
        let got1 = index2.get(b"key1").expect("key1 present");

        assert_eq!(got1, b"v1".to_vec());

        let got2 = index2.get(b"key2").expect("key2 present");

        assert_eq!(got2, b"v2".to_vec());

        Ok(())
    }

    #[test]
    fn test_compaction_thread_trigger_writes_aof_and_metrics() -> Result<(), StoreError> {
        let tmp = tempdir().unwrap();
        let snapshot_dir = tmp.path().join("snaps");

        fs::create_dir_all(&snapshot_dir).unwrap();

        let config = CompactionConfig {
            auto_compaction_enabled: true,
            compaction_check_interval: 1,
            enable_snapshots: false,
            snapshot_dir: snapshot_dir.clone(),
            ..Default::default()
        };
        let aof_path = tmp.path().join("aof_test.aof");

        File::create(&aof_path).unwrap();

        let index = Arc::new(ShardedIndex::new(crate::ShardingConfig::default()));

        index.insert(b"k1", b"val1".to_vec());
        index.insert(b"k2", b"val2".to_vec());

        let mut mgr = CompactionManager::new(aof_path.clone(), config.clone(), Arc::clone(&index))?;

        mgr.start()?;
        // Триггерим компакцию вручную
        mgr.trigger_compaction();

        // Ждём до 5 секунд, проверяя метрики
        let start = Instant::now();
        let mut ok = false;

        while start.elapsed() < Duration::from_secs(5) {
            let metrics = mgr.metrics();

            if metrics.compactions_total > 0 {
                ok = true;

                break;
            }

            thread::sleep(Duration::from_millis(50));
        }

        // Останавливаем менеджера
        mgr.shutdown()?;

        assert!(ok, "compaction did not run within timeout");

        // Убедимся, что AOF файл был записан и не пуст
        let meta = fs::metadata(&aof_path).unwrap();

        assert!(meta.len() > 0);

        Ok(())
    }
}
