//! File logging sink.
//!
//! Builds a non-blocking, rotating file writer and starts background
//! compression and retention tasks.

use std::{
    fs,
    sync::{Arc, LazyLock},
};

use tracing_appender::{non_blocking, non_blocking::WorkerGuard, rolling};
use tracing_subscriber::{layer::Layer as LayerTrait, registry::LookupSpan};

use crate::logging::{
    config::{LoggingConfig, RotationPolicy},
    formatter,
    sinks::rotation::{
        apply_retention_policy, compress_log_file, RetentionPolicy, RotationMetrics,
    },
};

type DynLayer<S> = Box<dyn LayerTrait<S> + Send + Sync>;

/// Global rotation metrics for monitoring.
pub static ROTATION_METRICS: LazyLock<Arc<RotationMetrics>> =
    LazyLock::new(|| Arc::new(RotationMetrics::new()));

/// Builds the file layer and returns it together with its worker guard.
///
/// # Errors
///
/// - Returns an error if the log directory or file appender cannot be created.
pub fn layer_with_config<S>(
    config: &LoggingConfig
) -> Result<(DynLayer<S>, WorkerGuard), Box<dyn std::error::Error>>
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    let log_dir = &config.log_dir;
    let filename = &config.file.filename;
    let rotation = config.file_rotation();
    let format = config.file_format();

    // Create the directory.
    fs::create_dir_all(log_dir)?;

    // File appender with the rotation policy.
    let file_appender = match rotation {
        RotationPolicy::Daily => rolling::daily(log_dir, filename),
        RotationPolicy::Hourly => rolling::hourly(log_dir, filename),
        RotationPolicy::Never => rolling::never(log_dir, filename),
        RotationPolicy::Size { mb } => {
            tracing::info!(size_mb = mb, "Using size-based rotation");

            // TODO: implement size-based rotation through a custom appender.
            // For now fall back to daily rotation with a warning.
            eprintln!(
                "Warning: Size-based rotation ({mb}MB) partially implemented, using daily rotation.\n\
                 Background cleanup will run periodically."
            );

            rolling::daily(log_dir, filename)
        }
    };

    let (non_blocking_writer, guard) = non_blocking(file_appender);

    // Use the formatter with the custom writer.
    let boxed_layer =
        formatter::build_file_formatter_from_config(config, format, non_blocking_writer);

    // Start background rotation tasks.
    start_rotation_tasks(config);

    Ok((boxed_layer, guard))
}

/// Returns the current rotation metrics.
#[must_use]
pub fn get_rotation_stats() -> super::rotation::RotationStats {
    ROTATION_METRICS.get_stats()
}

/// Starts background tasks for log rotation.
fn start_rotation_tasks(config: &LoggingConfig) {
    let log_dir = config.log_dir.clone();
    let compress_old = config.file.compress_old;
    let retention_days = config.file.retention_days.unwrap_or(config.retention_days);

    // Skip background task if no Tokio runtime is available.
    if tokio::runtime::Handle::try_current().is_err() {
        tracing::debug!("No tokio runtime found, skipping rotation background task (test mode).");
        return;
    }

    tokio::spawn(async move {
        #[allow(clippy::duration_suboptimal_units)]
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(3600));

        loop {
            interval.tick().await;

            if compress_old {
                if let Err(e) = compress_old_logs(&log_dir) {
                    tracing::error!(error = %e, "Failed to compress old logs");
                }
            }

            let policy = RetentionPolicy {
                age_days: Some(retention_days),
                files: None,
                total_size_bytes: None,
            };

            if let Err(e) = apply_retention_policy(&log_dir, &policy, &ROTATION_METRICS) {
                tracing::error!(error = %e, "Failed to apply retention policy");
            }

            let stats = ROTATION_METRICS.get_stats();
            tracing::info!(
                rotation_count = stats.rotation_count,
                compressed_count = stats.compressed_count,
                deleted_count = stats.deleted_count,
                deleted_mb = stats.deleted_bytes / 1024 / 1024,
                "Rotation statistics"
            );
        }
    });
}

/// Compresses old `.log` files that are not already gzipped.
fn compress_old_logs(log_dir: &std::path::Path) -> std::io::Result<()> {
    let entries = fs::read_dir(log_dir)?;

    for entry in entries {
        let entry = entry?;
        let path = entry.path();

        if path.is_file() {
            // Check the extension.
            if let Some(ext) = path.extension() {
                if ext == "log" {
                    // Check the age (older than one day).
                    if let Ok(metadata) = fs::metadata(&path) {
                        if let Ok(modified) = metadata.modified() {
                            if let Ok(duration) =
                                std::time::SystemTime::now().duration_since(modified)
                            {
                                if duration.as_secs() > 86400 {
                                    // Older than one day.
                                    if let Err(e) = compress_log_file(&path, &ROTATION_METRICS) {
                                        tracing::warn!(
                                            path = %path.display(),
                                            error = %e,
                                            "Failed to compress log file"
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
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
    use std::time::{Duration, SystemTime};

    use filetime::{set_file_mtime, FileTime};
    use tempfile::tempdir;
    use tracing::info;
    use tracing_subscriber::{prelude::*, registry::Registry};

    use super::*;
    use crate::logging::config::FileConfig;

    #[test]
    fn test_layer_with_config_creates_dir_and_returns_guard() {
        let dir = tempdir().unwrap();
        let cfg = LoggingConfig {
            log_dir: dir.path().to_path_buf(),
            file: FileConfig {
                filename: "test_zumic.log".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };

        assert!(dir.path().read_dir().unwrap().next().is_none());

        let (boxed_layer, guard) =
            layer_with_config::<Registry>(&cfg).expect("layer_with_config failed");
        let subscriber = Registry::default().with(boxed_layer);

        tracing::subscriber::with_default(subscriber, || {
            info!("hello from test_layer_with_config_creates_dir_and_returns_guard");
        });

        drop(guard);

        let found_any = std::fs::read_dir(cfg.log_dir).unwrap().any(|e| {
            let p = e.unwrap().path();
            p.is_file()
        });

        assert!(
            found_any,
            "expected at least one file in log_dir after creating layer"
        );
    }

    #[test]
    fn test_compress_old_logs_skips_recent_files() {
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("recent.log");

        std::fs::write(&log_path, b"recent").unwrap();

        let now = FileTime::from_system_time(SystemTime::now());

        set_file_mtime(&log_path, now).unwrap();

        compress_old_logs(dir.path()).expect("compress_old_logs failed");

        assert!(log_path.exists());

        let gz1 = dir.path().join("recent.log.gz");
        let gz2 = dir.path().join("recent.gz");

        assert!(
            !gz1.exists() && !gz2.exists(),
            "recent file should not be compressed"
        );
    }

    #[test]
    fn test_compress_old_logs_compresses_old_files() {
        let dir = tempdir().unwrap();
        let log_path = dir.path().join("old.log");

        std::fs::write(&log_path, b"very old").unwrap();

        // Set the modification time to three days ago.
        #[allow(clippy::duration_suboptimal_units)]
        let old_time =
            FileTime::from_system_time(SystemTime::now() - Duration::from_secs(3 * 86_400));

        set_file_mtime(&log_path, old_time).unwrap();
        // `compress_old_logs` may produce `old.log.gz` or `old.gz`; check for
        // either variant.
        compress_old_logs(dir.path()).expect("compress_old_logs failed");

        let gz1 = dir.path().join("old.log.gz");
        let gz2 = dir.path().join("old.gz");

        assert!(
            gz1.exists() || gz2.exists(),
            "expected compressed file (old.log.gz or old.gz) to be present"
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_start_rotation_tasks_runs_when_runtime_exists() {
        let dir = tempdir().unwrap();
        let cfg = LoggingConfig {
            log_dir: dir.path().to_path_buf(),
            file: FileConfig {
                compress_old: false,
                retention_days: Some(1),
                ..Default::default()
            },
            ..Default::default()
        };

        super::start_rotation_tasks(&cfg);

        // Let the spawned task spin up a tiny bit.
        tokio::task::yield_now().await;
    }
}
