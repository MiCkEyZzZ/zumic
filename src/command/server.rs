//! Server commands for connectivity checks, runtime information, and lifecycle
//! management.
//!
//! This module provides commands for interacting with the server and querying
//! or managing the current database state.
//!
//! The available commands include:
//!
//! - [`PingCommand`] checks server connectivity and optionally returns a custom
//!   response.
//! - [`EchoCommand`] returns the supplied message unchanged.
//! - [`DbSizeCommand`] returns the number of keys in the current database.
//! - [`InfoCommand`] retrieves server, memory, or statistics information.
//! - [`TimeCommand`] returns the current Unix timestamp and microseconds.
//! - [`SelectCommand`] selects a database; currently, only database index `0`
//!   is supported.
//! - [`SaveCommand`] saves the database state synchronously.
//! - [`BgSaveCommand`] saves the database state synchronously; background
//!   execution is not implemented yet.
//! - [`ShutdownCommand`] optionally saves the database and requests a graceful
//!   server shutdown.
//!
//! Commands return their results as [`Value`] instances and propagate
//! storage or argument errors through [`StoreError`].

use std::{
    fmt::Write as _,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    logging::slow_log::{slowlog_get, slowlog_len, slowlog_reset, SlowQueryEntry},
    CommandExecute, Sds, StorageEngine, StoreError, Value,
};

/// Total number of commands processed since the process started.
static TOTAL_COMMANDS_PROCESSED: AtomicU64 = AtomicU64::new(0);

/// Checks the server connection and optionally returns a custom response.
#[derive(Debug)]
pub struct PingCommand {
    /// Optional message to return instead of the default `PONG` response
    pub message: Option<String>,
}

impl CommandExecute for PingCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        match &self.message {
            Some(msg) => Ok(Value::Str(Sds::from_str(msg))),
            None => Ok(Value::Str(Sds::from_str("PONG"))),
        }
    }

    fn command_name(&self) -> &'static str {
        "PING"
    }
}

/// Returns the provided message without modification.
#[derive(Debug)]
pub struct EchoCommand {
    /// Message to return
    pub message: String,
}

impl CommandExecute for EchoCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        Ok(Value::Str(Sds::from_str(&self.message)))
    }

    fn command_name(&self) -> &'static str {
        "ECHO"
    }
}

/// Returns the number of keys in the current database.
#[derive(Debug)]
pub struct DbSizeCommand;

impl CommandExecute for DbSizeCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let size = store.dbsize()?;
        let size = i64::try_from(size).map_err(|_| StoreError::InvalidType)?;

        Ok(Value::Int(size))
    }

    fn command_name(&self) -> &'static str {
        "DBSIZE"
    }
}

/// Returns information about the server and its current state.
#[derive(Debug)]
pub struct InfoCommand {
    /// Optional information section to retrieve.
    ///
    /// Supported sections are `server`, `memory`, and `stats`.
    /// When omitted, the `server` section is returned.
    pub section: Option<String>,
}

impl InfoCommand {
    /// Renders the requested information section against `store`.
    ///
    /// # Errors
    ///
    /// - `StoreError::InvalidArgument` if an unknown section is requested.
    pub fn render(
        &self,
        store: &StorageEngine,
    ) -> Result<Value, StoreError> {
        let mut info = String::new();

        match self.section.as_deref() {
            Some("server") => Self::push_server(&mut info),
            Some("memory") => Self::push_memory(&mut info, store),
            Some("stats") => Self::push_stats(&mut info, store),
            Some(section) => {
                return Err(StoreError::InvalidArgument(format!(
                    "Unknown section: {section}"
                )));
            }
            None => {
                Self::push_server(&mut info);
                Self::push_memory(&mut info, store);
                Self::push_stats(&mut info, store);
            }
        }

        Ok(Value::Str(Sds::from_str(&info)))
    }

    /// Appends the `Server` section.
    fn push_server(info: &mut String) {
        info.push_str("# Server\r\n");
        writeln!(info, "zumic_version:{}", env!("CARGO_PKG_VERSION"))
            .expect("writing to String cannot fail");
        info.push_str("zumic_mode:standalone\r\n");
        writeln!(info, "os:{}", std::env::consts::OS).expect("writing to String cannot fail");
        writeln!(info, "arch_bits:{}", usize::BITS).expect("writing to String cannot fail");
    }

    /// Appends the `Memory` section.
    fn push_memory(
        info: &mut String,
        store: &StorageEngine,
    ) {
        let used_memory = store.used_memory();

        info.push_str("# Memory\r\n");
        writeln!(info, "used_memory:{used_memory}").expect("writing to String cannot fail");
        writeln!(info, "used_memory_human:{}", format_bytes(used_memory))
            .expect("writing to String cannot fail");
    }

    /// Appends the `Stats` section.
    fn push_stats(
        info: &mut String,
        store: &StorageEngine,
    ) {
        let dbsize = store.dbsize().unwrap_or(0);

        info.push_str("# Stats\r\n");
        writeln!(info, "total_keys:{dbsize}").expect("writing to String cannot fail");
        writeln!(
            info,
            "total_commands_processed:{}",
            total_commands_processed()
        )
        .expect("writing to String cannot fail");
    }
}

impl CommandExecute for InfoCommand {
    fn execute(
        &self,
        store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        self.render(store)
    }

    fn command_name(&self) -> &'static str {
        "INFO"
    }
}

/// Subcommand accepted by [`SlowLogCommand`].
#[derive(Debug)]
pub enum SlowLogSubcommand {
    /// Returns the most recent entries, optionally limited by a count.
    Get(Option<usize>),

    /// Returns the number of retained entries.
    Len,

    /// Removes all retained entries.
    Reset,
}

/// Inspects and resets the in-memory slow query log.
#[derive(Debug)]
pub struct SlowLogCommand {
    /// Operation to perform.
    pub subcommand: SlowLogSubcommand,
}

impl SlowLogCommand {
    /// Renders the subcommand result as a [`Value`].
    #[must_use]
    pub fn render(&self) -> Value {
        match self.subcommand {
            SlowLogSubcommand::Get(count) => Value::Array(
                slowlog_get(count)
                    .iter()
                    .map(slowlog_entry_to_value)
                    .collect(),
            ),
            SlowLogSubcommand::Len => Value::Int(i64::try_from(slowlog_len()).unwrap_or(i64::MAX)),
            SlowLogSubcommand::Reset => {
                slowlog_reset();
                Value::Str(Sds::from_str("OK"))
            }
        }
    }
}

impl CommandExecute for SlowLogCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        Ok(self.render())
    }

    fn command_name(&self) -> &'static str {
        "SLOWLOG"
    }
}

/// Converts a slow-log entry into the Redis-compatible reply shape:
/// `[id, timestamp, duration_us, [command, args...], client_addr, key]`.
fn slowlog_entry_to_value(entry: &SlowQueryEntry) -> Value {
    let mut args = Vec::with_capacity(entry.args().len() + 1);
    args.push(Value::Str(Sds::from_str(entry.command())));
    args.extend(
        entry
            .args()
            .iter()
            .map(|arg| Value::Str(Sds::from_str(arg))),
    );

    Value::Array(vec![
        Value::Int(i64::try_from(entry.id()).unwrap_or(i64::MAX)),
        Value::Int(entry.timestamp()),
        Value::Int(i64::try_from(entry.duration_us()).unwrap_or(i64::MAX)),
        Value::Array(args),
        entry
            .client_addr()
            .map_or(Value::Null, |addr| Value::Str(Sds::from_str(addr))),
        entry
            .key()
            .map_or(Value::Null, |key| Value::Str(Sds::from_str(key))),
    ])
}

/// Records that one more command has been processed.
pub fn record_command_processed() {
    TOTAL_COMMANDS_PROCESSED.fetch_add(1, Ordering::Relaxed);
}

/// Returns the total number of commands processed since startup.
#[must_use]
pub fn total_commands_processed() -> u64 {
    TOTAL_COMMANDS_PROCESSED.load(Ordering::Relaxed)
}

/// Formats a byte count using binary units.
fn format_bytes(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;

    let bytes_f = bytes as f64;

    if bytes_f >= GIB {
        format!("{:.2}G", bytes_f / GIB)
    } else if bytes_f >= MIB {
        format!("{:.2}M", bytes_f / MIB)
    } else if bytes_f >= KIB {
        format!("{:.2}K", bytes_f / KIB)
    } else {
        format!("{bytes}B")
    }
}

/// Returns the current server time as a Unix timestamp and microseconds.
#[derive(Debug)]
pub struct TimeCommand;

impl CommandExecute for TimeCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| StoreError::InvalidArgument(format!("Time error: {e}")))?;
        let seconds = i64::try_from(now.as_secs())
            .map_err(|_| StoreError::InvalidArgument("Timestamp overflow".into()))?;
        let micros = i64::from(now.subsec_micros());

        Ok(Value::Array(vec![Value::Int(seconds), Value::Int(micros)]))
    }

    fn command_name(&self) -> &'static str {
        "TIME"
    }
}

/// Selects the database with the specified index.
#[derive(Debug)]
pub struct SelectCommand {
    /// Zero-based index of the database to select.
    pub db: usize,
}

impl CommandExecute for SelectCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        // В Zumic пока поддерживается только одна БД (индекс 0)
        if self.db == 0 {
            Ok(Value::Str(Sds::from_str("OK")))
        } else {
            Err(StoreError::InvalidArgument(format!(
                "DB index is out of range. Zumic supports only DB 0, got {}",
                self.db
            )))
        }
    }

    fn command_name(&self) -> &'static str {
        "SELECT"
    }
}

/// Saves the current database state to disk synchronously.
#[derive(Debug)]
pub struct SaveCommand;

impl CommandExecute for SaveCommand {
    fn execute(
        &self,
        store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        store.save()?;
        Ok(Value::Str(Sds::from_str("OK")))
    }

    fn command_name(&self) -> &'static str {
        "SAVE"
    }
}

/// Saves the current database state and reports background-save initiation.
///
/// The current implementation performs the save synchronously. Background
/// execution is not implemented yet.
#[derive(Debug)]
pub struct BgSaveCommand;

impl CommandExecute for BgSaveCommand {
    fn execute(
        &self,
        store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        // TODO: Реализовать асинхронное сохранение
        store.save()?;

        Ok(Value::Str(Sds::from_str("Background saving started")))
    }

    fn command_name(&self) -> &'static str {
        "BGSAVE"
    }
}

/// Requests a graceful server shutdown, optionally saving the database first.
#[derive(Debug)]
pub struct ShutdownCommand {
    /// Whether to save the database before requesting shutdown.
    pub save: bool,
}

impl CommandExecute for ShutdownCommand {
    fn execute(
        &self,
        store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        if self.save {
            store.save()?;
        }

        // В реальности здесь должен быть сигнал серверу о завершении
        // Возвращаем специальное значение для обработки на уровне сервера
        Err(StoreError::ServerShutdown)
    }

    fn command_name(&self) -> &'static str {
        "SHUTDOWN"
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use serial_test::serial;

    use super::*;
    use crate::{
        logging::slow_log::{slowlog_reset, SlowQueryEntry, SLOW_LOG_HISTORY},
        InMemoryStore,
    };

    fn info_text(cmd: &InfoCommand) -> String {
        let store = StorageEngine::Memory(InMemoryStore::new());

        match cmd.render(&store).unwrap() {
            Value::Str(s) => s.as_str().unwrap().to_string(),
            other => panic!("expected a string reply, got {other:?}"),
        }
    }

    #[test]
    fn test_info_reports_real_version_and_stats() {
        let text = info_text(&InfoCommand { section: None });

        assert!(text.contains(&format!("zumic_version:{}", env!("CARGO_PKG_VERSION"))));
        assert!(text.contains("# Memory\r\n"));
        assert!(text.contains("used_memory:"));
        assert!(text.contains("total_commands_processed:"));
        assert!(!text.contains("zumic_version:0.4.0"));
    }

    #[test]
    fn test_info_memory_reflects_stored_data() {
        let store = StorageEngine::Memory(InMemoryStore::new());
        store
            .set(&Sds::from_str("key"), Value::Str(Sds::from_str("value")))
            .unwrap();

        assert!(store.used_memory() > 0);

        let cmd = InfoCommand {
            section: Some("memory".to_string()),
        };
        let text = match cmd.render(&store).unwrap() {
            Value::Str(s) => s.as_str().unwrap().to_string(),
            other => panic!("expected a string reply, got {other:?}"),
        };

        assert!(text.contains("# Memory\r\n"));
        assert!(!text.contains("# Stats\r\n"));
    }

    #[test]
    fn test_info_unknown_section_is_rejected() {
        let store = StorageEngine::Memory(InMemoryStore::new());
        let cmd = InfoCommand {
            section: Some("bogus".to_string()),
        };

        assert!(matches!(
            cmd.render(&store),
            Err(StoreError::InvalidArgument(_))
        ));
    }

    #[test]
    #[serial]
    fn test_slowlog_len_and_reset() {
        slowlog_reset();

        assert_eq!(
            SlowLogCommand {
                subcommand: SlowLogSubcommand::Len
            }
            .render(),
            Value::Int(0)
        );

        let entry = SlowQueryEntry::new("GET".to_string(), Duration::from_millis(5));
        SLOW_LOG_HISTORY.lock().push(entry, 10);

        assert_eq!(
            SlowLogCommand {
                subcommand: SlowLogSubcommand::Len
            }
            .render(),
            Value::Int(1)
        );

        assert_eq!(
            SlowLogCommand {
                subcommand: SlowLogSubcommand::Reset
            }
            .render(),
            Value::Str(Sds::from_str("OK"))
        );
        assert_eq!(
            SlowLogCommand {
                subcommand: SlowLogSubcommand::Len
            }
            .render(),
            Value::Int(0)
        );
    }

    #[test]
    #[serial]
    fn test_slowlog_get_returns_entries() {
        slowlog_reset();

        let entry = SlowQueryEntry::new("GET".to_string(), Duration::from_millis(5));
        SLOW_LOG_HISTORY.lock().push(entry, 10);

        let reply = SlowLogCommand {
            subcommand: SlowLogSubcommand::Get(Some(10)),
        }
        .render();

        match reply {
            Value::Array(entries) => assert_eq!(entries.len(), 1),
            other => panic!("expected an array reply, got {other:?}"),
        }

        slowlog_reset();
    }
}
