//! Logging configuration types.
//!
//! Defines [`LoggingConfig`] and its console, file, rotation, and slow-query
//! settings, including validation and environment overrides.

use std::{collections::HashMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::logging::formats::{CustomFields, SpanConfig, TimestampConfig};

/// Log output format.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    /// Structured JSON output.
    Json,
    /// Human-readable output for development.
    Pretty,
    /// Compact single-line output.
    Compact,
}

/// Log file rotation policy.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RotationPolicy {
    /// Rotate once per day.
    Daily,
    /// Rotate once per hour.
    Hourly,
    /// Rotate when the file exceeds `mb` megabytes.
    Size {
        /// Size threshold in megabytes.
        mb: u64,
    },
    /// Never rotate.
    Never,
}

/// Log file naming strategy.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum FileNamingStrategy {
    /// `zumic.log`
    Simple,
    /// `zumic-2025-10-06.log`
    #[default]
    Dated,
    /// `zumic-001.log`
    Sequential,
    /// `zumic-2025-10-06-001.log`
    Full,
}

/// Configuration for console output.
#[allow(
    clippy::struct_excessive_bools,
    reason = "These flags control independent console output options."
)]
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ConsoleConfig {
    /// Whether console output is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optional console-specific format override.
    pub format: Option<LogFormat>,
    /// Whether ANSI color codes are emitted.
    #[serde(default = "default_true")]
    pub with_ansi: bool,
    /// Whether the log target is included.
    #[serde(default = "default_true")]
    pub with_target: bool,
    /// Whether thread ids are included.
    #[serde(default = "default_false")]
    pub with_thread_ids: bool,
    /// Whether source line numbers are included.
    #[serde(default = "default_false")]
    pub with_line_numbers: bool,
}

/// File output configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FileConfig {
    /// Whether file output is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Base log file name.
    #[serde(default = "default_filename")]
    pub filename: String,
    /// Optional file-specific format override.
    pub format: Option<LogFormat>,
    /// Optional file-specific rotation policy.
    pub rotation: Option<RotationPolicy>,
    /// Optional maximum file size in megabytes.
    pub max_size_mb: Option<u64>,
    /// Optional retention period in days.
    pub retention_days: Option<u32>,
    /// Whether old log files are compressed.
    #[serde(default = "default_false")]
    pub compress_old: bool,
    /// Write buffer size in bytes.
    #[serde(default = "default_buffer_size")]
    pub buffer_size: usize,
    /// File naming strategy.
    #[serde(default)]
    pub naming: FileNamingStrategy,
    /// Whether the retention policy is applied automatically.
    #[serde(default = "default_true")]
    pub auto_cleanup: bool,
    /// Background cleanup interval in seconds.
    #[serde(default = "default_cleanup_interval")]
    pub cleanup_interval_secs: u64,
}

/// Complete logging system configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LoggingConfig {
    /// Global log level.
    #[serde(default = "default_level")]
    pub level: String,

    /// Log output format.
    #[serde(default)]
    pub format: LogFormat,

    /// Directory for log files.
    #[serde(default = "default_log_dir")]
    pub log_dir: PathBuf,

    /// Default file rotation policy.
    #[serde(default)]
    pub rotation: RotationPolicy,

    /// Whether console output is enabled.
    #[serde(default = "default_true")]
    pub console_enabled: bool,

    /// Whether file output is enabled.
    #[serde(default = "default_true")]
    pub file_enabled: bool,
    /// Maximum file size in megabytes.
    #[serde(default = "default_max_file_size")]
    pub max_file_size_mb: u64,
    /// Number of days to keep old logs.
    #[serde(default = "default_retention_days")]
    pub retention_days: u32,
    /// Console configuration.
    #[serde(default)]
    pub console: ConsoleConfig,
    /// File configuration.
    #[serde(default)]
    pub file: FileConfig,
    /// Per-module log levels.
    #[serde(default)]
    pub module_levels: Vec<String>,
    /// Custom fields such as instance id, version, environment, and hostname.
    #[serde(default)]
    pub custom_fields: CustomFields,

    /// Timestamp configuration.
    #[serde(default)]
    pub timestamp: TimestampConfig,

    /// Span configuration.
    #[serde(default)]
    pub span: SpanConfig,

    /// Slow query logging configuration.
    #[serde(default)]
    pub slow_log: SlowLogConfig,
}

/// Slow query logging configuration.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct SlowLogConfig {
    /// Whether slow query logging is enabled.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Dedicated file name for slow queries.
    #[serde(default = "default_slow_filename")]
    pub filename: String,
    /// Global threshold in milliseconds.
    #[serde(default = "default_slow_threshold")]
    pub threshold_ms: u64,
    /// Sampling rate in the range `0.0..=1.0`.
    #[serde(default = "default_sample_rate")]
    pub sample_rate: f64,
    /// Per-command thresholds in milliseconds.
    #[serde(default)]
    pub command_thresholds: HashMap<String, u64>,
    /// Whether backtraces are captured.
    #[serde(default = "default_false")]
    pub enable_backtrace: bool,
    /// Maximum logged argument length.
    #[serde(default = "default_max_args")]
    pub max_args_len: usize,
    /// Maximum number of entries retained in the in-memory slow log.
    #[serde(default = "default_slow_max_len")]
    pub max_len: usize,
}

impl LoggingConfig {
    /// Validates the configuration.
    ///
    /// # Errors
    ///
    /// - Returns an error for an invalid level, zero size or retention, a
    ///   malformed module directive, or when no output is enabled.
    pub fn validate(&self) -> Result<(), String> {
        let valid_levels = ["trace", "debug", "info", "warn", "error"];

        if !valid_levels.contains(&self.level.as_str()) {
            return Err(format!(
                "Invalid log level '{}'. Valid: {:?}",
                self.level, valid_levels
            ));
        }

        if self.max_file_size_mb == 0 {
            return Err("max_file_size_mb must be > 0".to_string());
        }

        if self.retention_days == 0 {
            return Err("retention_days must be > 0".to_string());
        }

        for level_spec in &self.module_levels {
            if !level_spec.contains('=') {
                return Err(format!(
                    "Invalid module level '{level_spec}'. Expected: 'module::path=level'"
                ));
            }
        }

        let console_enabled = self.console.enabled && self.console_enabled;
        let file_enabled = self.file.enabled && self.file_enabled;

        if !console_enabled && !file_enabled {
            return Err("At least one output must be enabled".to_string());
        }

        Ok(())
    }

    /// Applies environment variable overrides.
    pub fn apply_env_overrides(&mut self) {
        if let Ok(level) = std::env::var("ZUMIC_LOG_LEVEL") {
            self.level = level;
        }

        if let Ok(dir) = std::env::var("ZUMIC_LOG_DIR") {
            self.log_dir = PathBuf::from(dir);
        }

        if let Ok(format) = std::env::var("ZUMIC_LOG_FORMAT") {
            self.format = match format.to_lowercase().as_str() {
                "json" => LogFormat::Json,
                "pretty" => LogFormat::Pretty,
                "compact" => LogFormat::Compact,
                _ => self.format,
            };
        }

        if let Ok(val) = std::env::var("ZUMIC_LOG_CONSOLE") {
            self.console_enabled = val.parse().unwrap_or(self.console_enabled);
        }

        if let Ok(val) = std::env::var("ZUMIC_LOG_FILE") {
            self.file_enabled = val.parse().unwrap_or(self.file_enabled);
        }

        if self.module_levels.is_empty() {
            if let Ok(rust_log) = std::env::var("RUST_LOG") {
                self.module_levels = rust_log
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
        }
    }

    /// Returns the effective console format.
    ///
    /// When the console has no explicit override and the global format is
    /// [`LogFormat::Pretty`], the console falls back to [`LogFormat::Compact`].
    /// Pretty output includes source locations and span names (`at file:line on
    /// span`), which is useful in files but noisy in an interactive terminal.
    /// Set `logging.console.format` explicitly to keep pretty console output.
    #[must_use]
    pub fn console_format(&self) -> LogFormat {
        self.console.format.unwrap_or(match self.format {
            LogFormat::Pretty => LogFormat::Compact,
            other => other,
        })
    }

    /// Returns the effective file format.
    #[must_use]
    pub fn file_format(&self) -> LogFormat {
        self.file.format.unwrap_or(self.format)
    }

    /// Returns the effective rotation policy.
    #[must_use]
    pub fn file_rotation(&self) -> RotationPolicy {
        self.file
            .rotation
            .clone()
            .unwrap_or_else(|| self.rotation.clone())
    }

    /// Builds an [`EnvFilter`] directive string.
    #[must_use]
    pub fn build_filter_directive(&self) -> String {
        if self.module_levels.is_empty() {
            self.level.clone()
        } else {
            let mut directive = format!("zumic={}", self.level);

            for module_level in &self.module_levels {
                directive.push(',');
                directive.push_str(module_level);
            }

            directive
        }
    }

    /// Creates the log directory.
    ///
    /// # Errors
    ///
    /// - Returns an error if the directory cannot be created.
    pub fn ensure_log_dir(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.log_dir)
    }

    /// Returns the full path to the log file.
    #[must_use]
    pub fn log_file_path(&self) -> PathBuf {
        self.log_dir.join(&self.file.filename)
    }
}

impl Default for LoggingConfig {
    /// Builds the default logging configuration.
    fn default() -> Self {
        Self {
            level: default_level(),
            format: LogFormat::default(),
            log_dir: default_log_dir(),
            rotation: RotationPolicy::default(),
            console_enabled: true,
            file_enabled: true,
            max_file_size_mb: default_max_file_size(),
            retention_days: default_retention_days(),
            console: ConsoleConfig::default(),
            file: FileConfig::default(),
            module_levels: Vec::new(),
            custom_fields: CustomFields::default(),
            timestamp: TimestampConfig::default(),
            span: SpanConfig::default(),
            slow_log: SlowLogConfig::default(),
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for LogFormat {
    /// Uses pretty output in debug builds and JSON in release builds.
    fn default() -> Self {
        #[cfg(debug_assertions)]
        {
            LogFormat::Pretty
        }
        #[cfg(not(debug_assertions))]
        {
            LogFormat::Json
        }
    }
}

#[allow(clippy::derivable_impls)]
impl Default for RotationPolicy {
    /// Defaults to daily rotation.
    fn default() -> Self {
        RotationPolicy::Daily
    }
}

impl Default for ConsoleConfig {
    /// Builds the default console configuration.
    fn default() -> Self {
        Self {
            enabled: true,
            format: None,
            with_ansi: true,
            with_target: true,
            with_thread_ids: false,
            with_line_numbers: false,
        }
    }
}

impl Default for FileConfig {
    /// Builds the default file configuration.
    fn default() -> Self {
        Self {
            enabled: true,
            filename: "zumic.log".to_string(),
            format: None,
            rotation: None,
            max_size_mb: None,
            retention_days: None,
            compress_old: false,
            buffer_size: 8192,
            naming: FileNamingStrategy::default(),
            auto_cleanup: true,
            cleanup_interval_secs: 3600,
        }
    }
}

impl Default for SlowLogConfig {
    /// Builds the default slow-query configuration.
    fn default() -> Self {
        Self {
            enabled: true,
            filename: "slow-queries.log".to_string(),
            threshold_ms: 100,
            sample_rate: 1.0,
            command_thresholds: HashMap::new(),
            enable_backtrace: false,
            max_args_len: 256,
            max_len: 128,
        }
    }
}

// Serde default value helpers.
/// Returns the default log level.
fn default_level() -> String {
    "info".to_string()
}

/// Returns the default log directory.
fn default_log_dir() -> PathBuf {
    PathBuf::from("./logs")
}

/// Returns the default maximum file size in megabytes.
const fn default_max_file_size() -> u64 {
    100
}

/// Returns the default retention period in days.
const fn default_retention_days() -> u32 {
    30
}

/// Returns the default log file name.
fn default_filename() -> String {
    "zumic.log".to_string()
}

/// Returns the default write buffer size.
const fn default_buffer_size() -> usize {
    8192
}

/// Serde default returning `true`.
const fn default_true() -> bool {
    true
}

/// Serde default returning `false`.
const fn default_false() -> bool {
    false
}

/// Returns the default cleanup interval in seconds.
const fn default_cleanup_interval() -> u64 {
    3600 // 1 hour
}

/// Returns the default slow-query file name.
fn default_slow_filename() -> String {
    "slow-queries.log".to_string()
}

/// Returns the default slow-query threshold in milliseconds.
const fn default_slow_threshold() -> u64 {
    100 // 100 ms
}

/// Returns the default slow-query sample rate.
const fn default_sample_rate() -> f64 {
    1.0 // Log all queries.
}

/// Returns the default maximum logged argument length.
const fn default_max_args() -> usize {
    256
}

/// Returns the default maximum number of retained slow-log entries.
const fn default_slow_max_len() -> usize {
    128
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{env, fs, path::PathBuf};

    use super::*;

    // For simplicity, use `std::env::temp_dir` with a unique suffix.
    fn unique_tmp_dir(name: &str) -> PathBuf {
        let mut p = env::temp_dir();

        p.push(format!("zumic_test_{}_{}", name, std::process::id()));

        p
    }

    #[test]
    fn test_default_level_is_info() {
        let cfg = LoggingConfig::default();

        assert_eq!(cfg.level, "info");
    }

    #[test]
    fn test_defaults() {
        let cfg = LoggingConfig::default();
        assert_eq!(cfg.level, "info");
        assert!(cfg.log_dir.ends_with("logs"));
        assert!(cfg.max_file_size_mb > 0);
        assert!(cfg.retention_days > 0);
        // Console and file defaults.
        assert!(cfg.console_enabled);
        assert!(cfg.file_enabled);
    }

    #[test]
    fn test_validate_errors() {
        // Invalid level.
        let cfg = LoggingConfig {
            level: "nope".to_string(),
            ..Default::default()
        };

        assert!(
            cfg.validate().is_err(),
            "an invalid level must fail validation"
        );

        // `max_file_size_mb == 0`.
        let cfg = LoggingConfig {
            level: "info".to_string(),
            max_file_size_mb: 0,
            ..Default::default()
        };

        assert!(
            cfg.validate().is_err(),
            "max_file_size_mb == 0 must fail validation"
        );

        // `retention_days == 0`.
        let cfg = LoggingConfig {
            retention_days: 0,
            ..Default::default()
        };

        assert!(
            cfg.validate().is_err(),
            "retention_days == 0 must fail validation"
        );

        // `module_levels` entry without '='.
        let cfg = LoggingConfig {
            retention_days: 30,
            module_levels: vec!["bad_directive".to_string()],
            ..Default::default()
        };

        assert!(
            cfg.validate().is_err(),
            "module_levels without '=' must fail validation"
        );
    }

    #[test]
    fn test_validate_success() {
        let cfg = LoggingConfig::default();

        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn test_apply_env_overrides() {
        // Save the previous values so they can be restored.
        let prev_level = env::var("ZUMIC_LOG_LEVEL").ok();
        let prev_dir = env::var("ZUMIC_LOG_DIR").ok();
        let prev_format = env::var("ZUMIC_LOG_FORMAT").ok();
        let prev_rust_log = env::var("RUST_LOG").ok();

        env::set_var("ZUMIC_LOG_LEVEL", "debug");
        env::set_var("ZUMIC_LOG_DIR", "/tmp/zumic_logs_test");
        env::set_var("ZUMIC_LOG_FORMAT", "json");
        env::set_var("RUST_LOG", "zumic::engine=debug,zumic=info");

        let mut cfg = LoggingConfig::default();

        cfg.module_levels.clear();
        cfg.apply_env_overrides();

        assert_eq!(cfg.level, "debug");
        assert_eq!(cfg.log_dir, PathBuf::from("/tmp/zumic_logs_test"));
        assert_eq!(cfg.format, LogFormat::Json);
        assert_ne!(cfg.module_levels.len(), 0);

        // Restore the environment.
        if let Some(v) = prev_level {
            env::set_var("ZUMIC_LOG_LEVEL", v);
        } else {
            env::remove_var("ZUMIC_LOG_LEVEL");
        }
        if let Some(v) = prev_dir {
            env::set_var("ZUMIC_LOG_DIR", v);
        } else {
            env::remove_var("ZUMIC_LOG_DIR");
        }
        if let Some(v) = prev_format {
            env::set_var("ZUMIC_LOG_FORMAT", v);
        } else {
            env::remove_var("ZUMIC_LOG_FORMAT");
        }
        if let Some(v) = prev_rust_log {
            env::set_var("RUST_LOG", v);
        } else {
            env::remove_var("RUST_LOG");
        }
    }

    #[test]
    fn test_console_and_file_format_override() {
        let cfg = LoggingConfig {
            format: LogFormat::Json,
            console: ConsoleConfig {
                format: Some(LogFormat::Pretty),
                ..Default::default()
            },
            file: FileConfig {
                format: Some(LogFormat::Compact),
                ..Default::default()
            },
            ..Default::default()
        };

        assert_eq!(cfg.console_format(), LogFormat::Pretty);
        assert_eq!(cfg.file_format(), LogFormat::Compact);
    }

    #[test]
    fn test_file_rotation_priority() {
        let cfg = LoggingConfig {
            rotation: RotationPolicy::Daily,
            file: FileConfig {
                rotation: Some(RotationPolicy::Hourly),
                ..Default::default()
            },
            ..Default::default()
        };

        // `file.rotation` must take precedence.
        assert_eq!(cfg.file_rotation(), RotationPolicy::Hourly);

        // Remove `file.rotation` and check the global rotation.
        let cfg = LoggingConfig {
            rotation: RotationPolicy::Daily,
            file: FileConfig::default(),
            ..Default::default()
        };

        assert_eq!(cfg.file_rotation(), RotationPolicy::Daily);
    }

    #[test]
    fn test_build_filter_directive() {
        let cfg = LoggingConfig {
            level: "warn".to_string(),
            module_levels: vec![
                "zumic::engine=debug".to_string(),
                "zumic::network=trace".to_string(),
            ],
            ..Default::default()
        };
        let directive = cfg.build_filter_directive();

        assert!(directive.starts_with("zumic=warn"));
        assert!(directive.contains("zumic::engine=debug"));
        assert!(directive.contains("zumic::network=trace"));
    }

    #[test]
    fn test_ensure_log_dir_and_log_path() {
        let tmp = unique_tmp_dir("logs");
        let _ = fs::remove_dir_all(&tmp);
        let cfg = LoggingConfig {
            log_dir: tmp.clone(),
            file: FileConfig {
                filename: "test_zumic.log".to_string(),
                ..Default::default()
            },
            ..Default::default()
        };

        assert!(cfg.ensure_log_dir().is_ok());
        assert!(tmp.exists() && tmp.is_dir());

        let path = cfg.log_file_path();

        assert!(path.ends_with("test_zumic.log"));

        let _ = fs::remove_dir_all(&tmp);
    }
}
