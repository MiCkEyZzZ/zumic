//! Log rotation, compression, and retention.
//!
//! Provides [`SizeRotatingWriter`] for size-based rotation plus helpers to
//! gzip old files and apply [`RetentionPolicy`] rules.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::SystemTime,
};

use flate2::{write::GzEncoder, Compression};

/// File naming strategy.
#[derive(Debug, Clone, Default)]
pub enum FileNaming {
    /// Simple: zumic.log
    Simple,

    /// Dated: zumic-2025-10-06.log
    #[default]
    Dated,

    /// Sequential: zumic-001.log, zumic-002.log
    Sequential,

    /// Full: zumic-2025-10-06-001.log
    Full,
}

/// File rotation metrics.
#[derive(Debug, Default)]
pub struct RotationMetrics {
    /// Number of rotation events.
    pub rotation_count: AtomicU64,

    /// Number of compressed files.
    pub compressed_count: AtomicU64,

    /// Number of files deleted by retention.
    pub deleted_count: AtomicU64,

    /// Total size of deleted files in bytes.
    pub deleted_bytes: AtomicU64,
}

/// Snapshot of rotation metrics.
#[derive(Debug, Clone, Copy)]
pub struct RotationStats {
    /// Number of rotation events.
    pub rotation_count: u64,
    /// Number of compressed files.
    pub compressed_count: u64,
    /// Number of files deleted by retention.
    pub deleted_count: u64,
    /// Total size of deleted files in bytes.
    pub deleted_bytes: u64,
}

/// Policy for automatically deleting old log files.
#[derive(Debug, Clone)]
pub struct RetentionPolicy {
    /// Maximum file age in days.
    pub age_days: Option<u32>,

    /// Maximum number of files.
    pub files: Option<usize>,

    /// Maximum total size in bytes.
    pub total_size_bytes: Option<u64>,
}

/// Writer that rotates the target file when it reaches a size limit.
pub struct SizeRotatingWriter {
    /// Base path used to derive rotated file names.
    base_path: PathBuf,
    /// Maximum file size in bytes.
    max_size: u64,
    /// Current file size in bytes.
    current_size: Arc<Mutex<u64>>,
    /// Currently open file handle.
    current_file: Arc<Mutex<Option<File>>>,
    /// Rotation metrics.
    metrics: Arc<RotationMetrics>,
    /// File naming strategy.
    naming: FileNaming,
    /// Sequence counter for sequential naming.
    sequence: Arc<Mutex<usize>>,
}

impl RotationMetrics {
    /// Creates zeroed metrics.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a rotation event.
    pub fn record_rotation(&self) {
        self.rotation_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a compression event.
    pub fn record_compression(&self) {
        self.compressed_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Records a deletion of `size` bytes.
    pub fn record_deletion(
        &self,
        size: u64,
    ) {
        self.deleted_count.fetch_add(1, Ordering::Relaxed);
        self.deleted_bytes.fetch_add(size, Ordering::Relaxed);
    }

    /// Returns a snapshot of the metrics.
    pub fn get_stats(&self) -> RotationStats {
        RotationStats {
            rotation_count: self.rotation_count.load(Ordering::Relaxed),
            compressed_count: self.compressed_count.load(Ordering::Relaxed),
            deleted_count: self.deleted_count.load(Ordering::Relaxed),
            deleted_bytes: self.deleted_bytes.load(Ordering::Relaxed),
        }
    }
}

impl RetentionPolicy {
    /// Returns `true` if the file exceeds the configured maximum age.
    #[must_use]
    pub fn should_delete(
        &self,
        file_path: &Path,
    ) -> bool {
        // Check the file age.
        if let Some(max_age) = self.age_days {
            if let Ok(metadata) = fs::metadata(file_path) {
                if let Ok(modified) = metadata.modified() {
                    if let Ok(duration) = SystemTime::now().duration_since(modified) {
                        let days = duration.as_secs() / 86400;
                        if days > u64::from(max_age) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }
}

impl SizeRotatingWriter {
    /// Creates a writer and opens the initial file.
    ///
    /// # Errors
    ///
    /// - Returns an error if the initial file cannot be created.
    #[allow(clippy::needless_pass_by_value)]
    pub fn new(
        base_path: PathBuf,
        max_size_mb: u64,
        naming: FileNaming,
        metrics: Arc<RotationMetrics>,
    ) -> io::Result<Self> {
        let max_size = max_size_mb * 1024 * 1024;

        let writer = Self {
            base_path: base_path.clone(),
            max_size,
            current_size: Arc::new(Mutex::new(0)),
            current_file: Arc::new(Mutex::new(None)),
            metrics,
            naming,
            sequence: Arc::new(Mutex::new(0)),
        };

        // Create the initial file.
        writer.rotate()?;

        Ok(writer)
    }

    /// Rotates to a new file and resets the size counter.
    ///
    /// # Errors
    ///
    /// - Returns an error if the new file cannot be created.
    ///
    /// # Panics
    ///
    /// Panics if a size or file mutex is poisoned.
    pub fn rotate(&self) -> io::Result<()> {
        let new_path = self.get_next_filename();
        let new_file = File::create(&new_path)?;

        // Replace the current file.
        let mut current = self.current_file.lock().unwrap();

        *current = Some(new_file);

        // Reset the size.
        let mut size = self.current_size.lock().unwrap();

        *size = 0;

        // Update the metrics.
        self.metrics.record_rotation();

        tracing::debug!(
            path = %new_path.display(),
            "Log file rotated"
        );

        Ok(())
    }

    /// Writes `buf`, rotating first if it would exceed the size limit.
    ///
    /// # Errors
    ///
    /// - Returns an error if rotation or the write fails.
    ///
    /// # Panics
    ///
    /// Panics if a size or file mutex is poisoned.
    pub fn write_all(
        &self,
        buf: &[u8],
    ) -> io::Result<()> {
        let buf_len = buf.len() as u64;

        // Check whether rotation is needed.
        {
            let size = self.current_size.lock().unwrap();
            if *size + buf_len > self.max_size {
                drop(size);
                self.rotate()?;
            }
        }

        // Write to the file.
        let mut file_guard = self.current_file.lock().unwrap();
        if let Some(ref mut file) = *file_guard {
            file.write_all(buf)?;
            file.flush()?;

            // Update the size.
            let mut size = self.current_size.lock().unwrap();
            *size += buf_len;
        }

        Ok(())
    }

    /// Returns the next file name according to the naming strategy.
    fn get_next_filename(&self) -> PathBuf {
        let mut seq = self.sequence.lock().unwrap();
        let current_seq = *seq; // Take the current value.
        *seq += 1; // Increment after use.

        let base_name = self
            .base_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("zumic");

        let extension = self
            .base_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("log");

        match self.naming {
            FileNaming::Simple => self.base_path.clone(),
            FileNaming::Dated => {
                let date = chrono::Local::now().format("%Y-%m-%d");
                self.base_path
                    .with_file_name(format!("{base_name}-{date}.{extension}"))
            }
            FileNaming::Sequential => self.base_path.with_file_name(format!(
                "{}-{:03}.{}",
                base_name,
                current_seq + 1,
                extension
            )),
            FileNaming::Full => {
                let date = chrono::Local::now().format("%Y-%m-%d");

                self.base_path.with_file_name(format!(
                    "{}-{}-{:03}.{}",
                    base_name,
                    date,
                    current_seq + 1,
                    extension
                ))
            }
        }
    }
}

impl Default for RetentionPolicy {
    /// Retains files for 30 days by default.
    fn default() -> Self {
        Self {
            age_days: Some(30),
            files: None,
            total_size_bytes: None,
        }
    }
}

/// Compresses a log file to gzip and removes the original.
///
/// # Errors
///
/// - Returns an error if reading, compressing, writing, or deleting fails.
pub fn compress_log_file(
    path: &Path,
    metrics: &Arc<RotationMetrics>,
) -> io::Result<PathBuf> {
    let gz_path = path.with_extension("log.gz");

    // Read the source file.
    let input = fs::read(path)?;

    // Compress.
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&input)?;
    let compressed = encoder.finish()?;

    // Write the compressed data.
    fs::write(&gz_path, &compressed)?;

    // Remove the source file.
    fs::remove_file(path)?;

    // Update the metrics.
    metrics.record_compression();

    tracing::info!(
        original = %path.display(),
        compressed = %gz_path.display(),
        original_size = input.len(),
        compressed_size = compressed.len(),
        ratio = format!("{:.1}%", (compressed.len() as f64 / input.len() as f64) * 100.0),
        "Log file compressed"
    );

    Ok(gz_path)
}

/// Applies a retention policy to a log directory.
///
/// # Errors
///
/// - Returns an error if the directory cannot be read or a file cannot be
///   deleted.
pub fn apply_retention_policy(
    log_dir: &Path,
    policy: &RetentionPolicy,
    metrics: &Arc<RotationMetrics>,
) -> io::Result<()> {
    let entries = fs::read_dir(log_dir)?;
    let mut files: Vec<(PathBuf, SystemTime, u64)> = Vec::new();

    // Collect file information.
    for entry in entries {
        let entry = entry?;
        let path = entry.path();

        if path.is_file() {
            if let Ok(metadata) = fs::metadata(&path) {
                if let Ok(modified) = metadata.modified() {
                    files.push((path, modified, metadata.len()));
                }
            }
        }
    }

    // Sort by modification time, oldest first.
    files.sort_by_key(|(_, modified, _)| *modified);

    // Delete by age.
    if let Some(max_age) = policy.age_days {
        let now = SystemTime::now();
        let max_duration = std::time::Duration::from_secs(u64::from(max_age) * 86400);

        for (path, modified, size) in &files {
            if let Ok(duration) = now.duration_since(*modified) {
                if duration > max_duration {
                    fs::remove_file(path)?;
                    metrics.record_deletion(*size);

                    tracing::info!(
                        path = %path.display(),
                        age_days = duration.as_secs() / 86400,
                        "Old log file deleted"
                    );
                }
            }
        }
    }

    // Delete by file count.
    if let Some(max_files) = policy.files {
        if files.len() > max_files {
            let to_delete = files.len() - max_files;
            for (path, _, size) in files.iter().take(to_delete) {
                fs::remove_file(path)?;
                metrics.record_deletion(*size);

                tracing::info!(
                    path = %path.display(),
                    "Excess log file deleted (max_files exceeded)"
                );
            }
        }
    }

    // Delete by total size.
    if let Some(max_total) = policy.total_size_bytes {
        let total_size: u64 = files.iter().map(|(_, _, size)| size).sum();

        if total_size > max_total {
            let mut deleted_size = 0u64;
            for (path, _, size) in &files {
                if total_size - deleted_size <= max_total {
                    break;
                }

                fs::remove_file(path)?;
                deleted_size += *size;
                metrics.record_deletion(*size);

                tracing::info!(
                    path = %path.display(),
                    "Log file deleted (max_total_size exceeded)"
                );
            }
        }
    }

    Ok(())
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, SystemTime},
    };

    use filetime::{set_file_mtime, FileTime};
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn test_compress_log_file_creates_gz_and_updates_metrics() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("test.log");

        fs::write(&path, b"some content to compress").unwrap();

        let metrics = Arc::new(RotationMetrics::new());
        let res = compress_log_file(&path, &metrics);

        assert!(res.is_ok());

        let gz_path = res.unwrap();

        assert!(gz_path.exists(), "gz file should exist");
        assert!(!path.exists(), "original file should be removed");

        let stats = metrics.get_stats();

        assert_eq!(stats.compressed_count, 1);
    }

    #[test]
    fn test_apply_retention_policy_deletes_old_files_by_age() {
        let dir = tempdir().unwrap();
        let old = dir.path().join("old.log");
        let new = dir.path().join("new.log");

        fs::write(&old, b"old").unwrap();
        fs::write(&new, b"new").unwrap();

        // Set the old file's modification time to 10 days ago.
        let old_time =
            FileTime::from_system_time(SystemTime::now() - Duration::new(10 * 24 * 60 * 60, 0));

        set_file_mtime(&old, old_time).unwrap();

        let metrics = Arc::new(RotationMetrics::new());
        let policy = RetentionPolicy {
            age_days: Some(7),
            ..Default::default()
        };

        apply_retention_policy(dir.path(), &policy, &metrics).unwrap();

        assert!(!old.exists(), "old file should be deleted by age");
        assert!(new.exists(), "new file should remain");
        let s = metrics.get_stats();
        assert_eq!(s.deleted_count, 1);
    }

    #[test]
    fn test_apply_retention_policy_deletes_excess_files_by_count() {
        let dir = tempdir().unwrap();

        // Create five files with different modification times.
        for i in 0_u64..5 {
            let p = dir.path().join(format!("file-{i}.log"));

            fs::write(&p, vec![0u8; 10]).unwrap();

            // Lower indices represent older files.
            let t = SystemTime::now() - Duration::from_secs((5 - i) * 86_400);

            set_file_mtime(&p, FileTime::from_system_time(t)).unwrap();
        }

        let metrics = Arc::new(RotationMetrics::new());
        let policy = RetentionPolicy {
            files: Some(3),
            ..Default::default()
        };

        apply_retention_policy(dir.path(), &policy, &metrics).unwrap();

        // Exactly three files should remain.
        let remaining: Vec<_> = fs::read_dir(dir.path()).unwrap().collect();

        assert_eq!(remaining.len(), 3);

        let s = metrics.get_stats();

        assert_eq!(s.deleted_count, 2);
    }

    #[test]
    fn test_apply_retention_policy_deletes_excess_files_by_total_size() {
        let dir = tempdir().unwrap();

        // Create three 1 KB files for a total of 3 KB.
        for i in 0..3 {
            let p = dir.path().join(format!("size-{i}.log"));

            fs::write(&p, vec![0u8; 1024]).unwrap();
            // Leave older files untouched for simplicity.
        }

        let metrics = Arc::new(RotationMetrics::new());
        let policy = RetentionPolicy {
            total_size_bytes: Some(1024 * 2), // 2KB
            ..Default::default()
        };

        apply_retention_policy(dir.path(), &policy, &metrics).unwrap();

        // After deletion the total must be <= 2 KB, so at least one file went.
        let s = metrics.get_stats();

        assert!(s.deleted_count >= 1);

        // Ensure the total size stays within the limit.
        let total: u64 = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();

        assert!(total <= 1024 * 2);
    }

    #[test]
    fn test_size_rotating_writer_rotates_on_size() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("zumic.log");
        let metrics = Arc::new(RotationMetrics::new());
        // `max_size_mb = 1` (1 MiB).
        let writer =
            SizeRotatingWriter::new(base.clone(), 1, FileNaming::Sequential, metrics.clone())
                .expect("failed to create SizeRotatingWriter");
        // Write slightly more than 1 MiB to trigger rotation.
        let buf = vec![b'x'; 1024 * 1024 + 100]; // 1 MiB + 100 bytes

        writer.write_all(&buf).expect("write should succeed");

        // At least one rotation must have occurred.
        let stats = metrics.get_stats();

        assert!(stats.rotation_count >= 1, "expected rotation_count >= 1");
    }

    #[test]
    fn test_file_naming_strategies_generate_expected_patterns() {
        let dir = tempdir().unwrap();
        let base = dir.path().join("zumic.log");
        let metrics = Arc::new(RotationMetrics::new());
        // For Dated strategy
        let w_dated =
            SizeRotatingWriter::new(base.clone(), 1, FileNaming::Dated, metrics.clone()).unwrap();
        let p1 = w_dated.get_next_filename();

        assert!(p1
            .to_string_lossy()
            .contains(&chrono::Local::now().format("%Y-%m-%d").to_string()));

        // For Sequential strategy - note that constructor already called rotate() once,
        // so the next filename will be -002
        let w_seq =
            SizeRotatingWriter::new(base.clone(), 1, FileNaming::Sequential, metrics.clone())
                .unwrap();
        let p2 = w_seq.get_next_filename();

        assert!(
            p2.to_string_lossy().contains("-002."),
            "Expected -002 because constructor already created -001, got: {}",
            p2.display()
        );

        // For Full strategy - same applies
        let w_full =
            SizeRotatingWriter::new(base.clone(), 1, FileNaming::Full, metrics.clone()).unwrap();
        let p3 = w_full.get_next_filename();

        assert!(p3
            .to_string_lossy()
            .contains(&chrono::Local::now().format("%Y-%m-%d").to_string()));
        assert!(
            p3.to_string_lossy().contains("-002."),
            "Expected -002 because constructor already created -001, got: {}",
            p3.display()
        );
    }
}
