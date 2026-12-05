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
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{CommandExecute, Sds, StorageEngine, StoreError, Value};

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

impl CommandExecute for InfoCommand {
    fn execute(
        &self,
        store: &mut crate::StorageEngine,
    ) -> Result<crate::Value, crate::StoreError> {
        let mut info = String::new();

        match self.section.as_deref() {
            Some("server") | None => {
                info.push_str("# Server\r\n");
                info.push_str("zumic_version:0.4.0\r\n");
                info.push_str("zumic_mode:standalone\r\n");
                info.push_str("os:Linux\r\n");
                info.push_str("arch_bits:64\r\n");
            }
            Some("memory") => {
                info.push_str("# Memory\r\n");
                info.push_str("used_memory:0\r\n");
                info.push_str("used_memory_human:0B\r\n");
            }
            Some("stats") => {
                info.push_str("# Stats\r\n");

                let dbsize = store.dbsize().unwrap_or(0);

                writeln!(info, "total_keys:{dbsize}\r").expect("writing to String cannot fail");
                info.push_str("total_commands_processed:0\r\n");
            }
            Some(section) => {
                return Err(StoreError::InvalidArgument(format!(
                    "Unknown section: {section}"
                )));
            }
        }
        Ok(Value::Str(Sds::from_str(&info)))
    }

    fn command_name(&self) -> &'static str {
        "INFO"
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
