//! High-level asynchronous client API for the Zumic server.
//!
//! This module provides [`ZumicClient`], which exposes a convenient
//! interface for interacting with a Zumic server through the ZSP protocol.
//!
//! The client manages a [`ClientConnection`], applies connection and I/O
//! timeouts, and provides methods for authentication, key-value operations,
//! arithmetic commands, and generic command execution.
//!
//! Connection behavior and authentication credentials are configured through
//! [`ClientConfig`].

use std::{net::SocketAddr, time::Duration};

use tracing::{debug, info};
use zumic_error::{ClientError, ZumicResult as ClientResult};

use crate::{
    client::ClientConnection,
    zsp::{Command, Response},
    Sds, Value,
};

/// Configuration options for a [`ZumicClient`] instance.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Maximum time allowed for establishing a TCP connection.
    pub connect_timeout: Duration,

    /// Maximum time allowed for an individual read operation.
    pub read_timeout: Duration,

    /// Maximum time allowed for an individual write or flush operation.
    pub write_timeout: Duration,

    /// Optional password used for server authentication.
    pub password: Option<String>,

    /// Optional username used for server authentication.
    pub username: Option<String>,
}

/// High-level asynchronous client for interacting with a Zumic server.
pub struct ZumicClient {
    connection: ClientConnection,
    config: ClientConfig,
    authenticated: bool,
}

impl ZumicClient {
    /// Establishes a connection to a Zumic server.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying TCP connection cannot be
    ///   established or the connection attempt exceeds the configured
    ///   connection timeout.
    pub async fn connect(
        addr: SocketAddr,
        config: ClientConfig,
    ) -> ClientResult<Self> {
        info!("Connecting to Zumic server: {addr}");

        let connection = ClientConnection::connect(
            addr,
            config.connect_timeout,
            config.read_timeout,
            config.write_timeout,
        )
        .await?;
        let client = Self {
            connection,
            config,
            authenticated: true,
        };

        // // Используем поле структуры
        // if client.config.password.is_none() {
        //     client.authenticate().await?;
        // }

        info!("Successfully connected to {addr}");
        Ok(client)
    }

    /// Authenticates the client with the connected server.
    ///
    /// # Errors
    ///
    /// - No password is configured.
    /// - The server rejects the supplied credentials.
    /// - The server returns an unexpected response.
    /// - Sending the authentication command or receiving its response fails.
    pub async fn authenticate(&mut self) -> ClientResult<()> {
        let password =
            self.config
                .password
                .clone()
                .ok_or_else(|| ClientError::AuthenticationFailed {
                    reason: "No password provided".to_string(),
                })?;

        debug!("Authenticating on the server");

        let command = Command::Auth {
            user: self.config.username.clone(),
            pass: password,
        };

        match self.connection.execute_command(&command).await? {
            Response::Ok => {
                self.authenticated = true;
                info!("Authentication successful");
                Ok(())
            }
            Response::Error(msg) => Err(ClientError::AuthenticationFailed { reason: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Checks whether the server is reachable by sending a `PING` command.
    ///
    /// # Errors
    ///
    /// - The server returns an error response.
    /// - The response has an unexpected format.
    /// - Sending the command or receiving the response fails.
    pub async fn ping(&mut self) -> ClientResult<bool> {
        debug!("Sending PING");

        let response = self
            .connection
            .execute_command(&Command::Ping { message: None })
            .await?;

        match response {
            Response::Ok => Ok(true),
            Response::String(ref s) if s == "PONG" => Ok(true),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Retrieves the value associated with a key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn get(
        &mut self,
        key: &str,
    ) -> ClientResult<Option<Value>> {
        debug!("GET {key}");

        let command = Command::Get {
            key: key.to_string(),
        };
        let response = self.connection.execute_command(&command).await?;

        match response {
            Response::Value(val) => Ok(Some(val)),
            Response::NotFound => Ok(None),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Stores a value under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn set(
        &mut self,
        key: &str,
        value: Value,
    ) -> ClientResult<()> {
        debug!("SET {key} = {value:?}");

        let command = Command::Set {
            key: key.to_string(),
            value,
        };
        let response = self.connection.execute_command(&command).await?;

        match response {
            Response::Ok => Ok(()),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Deletes the specified key from the server.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn del(
        &mut self,
        key: &str,
    ) -> ClientResult<bool> {
        debug!("DEL {key}");

        let command = Command::Del {
            key: key.to_string(),
        };
        let response = self.connection.execute_command(&command).await?;

        match response {
            Response::Integer(1) => Ok(true),
            Response::Integer(0) => Ok(false),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Increments the integer value stored at the specified key by one.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn incr(
        &mut self,
        key: &str,
    ) -> ClientResult<i64> {
        debug!("INCR {key}");

        let response = self
            .connection
            .execute_command(&Command::Incr {
                key: key.to_string(),
            })
            .await?;

        match response {
            Response::Integer(n) => Ok(n),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Increments the integer value stored at the specified key by an amount.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn incrby(
        &mut self,
        key: &str,
        value: i64,
    ) -> ClientResult<i64> {
        debug!("INCRBY {key} {value}");

        let response = self
            .connection
            .execute_command(&Command::IncrBy {
                key: key.to_string(),
                value,
            })
            .await?;

        match response {
            Response::Integer(n) => Ok(n),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Decrements the integer value stored at the specified key by one.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn decr(
        &mut self,
        key: &str,
    ) -> ClientResult<i64> {
        debug!("DECR {key}");

        let response = self
            .connection
            .execute_command(&Command::Decr {
                key: key.to_string(),
            })
            .await?;

        match response {
            Response::Integer(n) => Ok(n),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Decrements the integer value stored at the specified key by an amount.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server reports an operation failure, returns
    ///   an unexpected response, or the request-response exchange fails.
    pub async fn decrby(
        &mut self,
        key: &str,
        value: i64,
    ) -> ClientResult<i64> {
        debug!("DECRBY {key} {value}");

        let response = self
            .connection
            .execute_command(&Command::DecrBy {
                key: key.to_string(),
                value,
            })
            .await?;

        match response {
            Response::Integer(n) => Ok(n),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Returns the supplied message from the server.
    ///
    /// # Errors
    pub async fn echo(
        &mut self,
        message: &str,
    ) -> ClientResult<String> {
        debug!("ECHO {message}");

        let response = self
            .connection
            .execute_command(&Command::Echo(message.to_string()))
            .await?;

        match response {
            Response::String(s) => Ok(s),
            Response::Value(Value::Str(s)) => Ok(String::from_utf8_lossy(s.as_bytes()).to_string()),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Sets multiple key-value pairs.
    ///
    /// # Errors
    pub async fn mset(
        &mut self,
        entries: Vec<(String, Value)>,
    ) -> ClientResult<()> {
        debug!("MSET {} entries", entries.len());

        let response = self
            .connection
            .execute_command(&Command::MSet { entries })
            .await?;

        match response {
            Response::Ok => Ok(()),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Gets multiple keys.
    ///
    /// # Errors
    pub async fn mget(
        &mut self,
        keys: Vec<String>,
    ) -> ClientResult<Vec<Option<Value>>> {
        debug!("MGET {} keys", keys.len());

        let response = self
            .connection
            .execute_command(&Command::MGet { keys: keys.clone() })
            .await?;

        match response {
            Response::Value(Value::Array(values)) => Ok(values
                .into_iter()
                .map(|v| {
                    if matches!(v, Value::Null) {
                        None
                    } else {
                        Some(v)
                    }
                })
                .collect()),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Renames a key.
    ///
    /// # Errors
    pub async fn rename(
        &mut self,
        from: &str,
        to: &str,
    ) -> ClientResult<()> {
        debug!("RENAME {from} {to}");

        let response = self
            .connection
            .execute_command(&Command::Rename {
                from: from.to_string(),
                to: to.to_string(),
            })
            .await?;

        match response {
            Response::Ok | Response::String(_) => Ok(()),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Renames a key only if destination does not exist.
    ///
    /// # Errors
    pub async fn renamenx(
        &mut self,
        from: &str,
        to: &str,
    ) -> ClientResult<bool> {
        debug!("RENAMENX {from} {to}");

        let response = self
            .connection
            .execute_command(&Command::RenameNx {
                from: from.to_string(),
                to: to.to_string(),
            })
            .await?;

        match response {
            Response::Integer(1) => Ok(true),
            Response::Integer(0) => Ok(false),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Sets a key only if it does not exist.
    ///
    /// # Errors
    pub async fn setnx(
        &mut self,
        key: &str,
        value: Value,
    ) -> ClientResult<bool> {
        debug!("SETNX {key} = {value:?}");

        let response = self
            .connection
            .execute_command(&Command::SetNx {
                key: key.to_string(),
                value,
            })
            .await?;

        match response {
            Response::Integer(1) => Ok(true),
            Response::Integer(0) => Ok(false),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Returns server info.
    ///
    /// # Errors
    pub async fn info(
        &mut self,
        section: Option<String>,
    ) -> ClientResult<Value> {
        debug!("INFO {section:?}");

        let response = self
            .connection
            .execute_command(&Command::Info { section })
            .await?;

        match response {
            Response::Value(v) => Ok(v),
            Response::String(s) => Ok(Value::Str(Sds::from_str(&s))),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Runs SLOWLOG subcommand.
    ///
    /// # Errors
    pub async fn slowlog(
        &mut self,
        subcommand: String,
        count: Option<usize>,
    ) -> ClientResult<Value> {
        debug!("SLOWLOG {subcommand} {count:?}");

        let response = self
            .connection
            .execute_command(&Command::SlowLog { subcommand, count })
            .await?;

        match response {
            Response::Ok => Ok(Value::Str(Sds::from_str("OK"))),
            Response::Value(v) => Ok(v),
            Response::Integer(n) => Ok(Value::Int(n)),
            Response::String(s) => Ok(Value::Str(Sds::from_str(&s))),
            Response::Error(msg) => Err(ClientError::ServerError { message: msg }.into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Executes a protocol command and returns the server response.
    ///
    /// # Errors
    ///
    /// - Returns an error if sending the command or receiving the response
    ///   fails.
    pub async fn execute(
        &mut self,
        command: Command,
    ) -> ClientResult<Response> {
        debug!("Executing command: {command:?}");

        self.connection.execute_command(&command).await
    }

    /// Returns the socket address of the connected server.
    #[must_use]
    pub const fn server_addr(&self) -> SocketAddr {
        self.connection.server_addr()
    }

    /// Returns whether the client is marked as authenticated.
    #[must_use]
    pub const fn is_authenticated(&self) -> bool {
        self.authenticated
    }

    /// Closes the underlying connection to the server.
    ///
    /// # Errors
    ///
    /// - Returns an error if shutting down the connection fails.
    pub async fn close(self) -> ClientResult<()> {
        info!("Closing connection to the server");

        self.connection.close().await
    }
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(5),
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(10),
            password: None,
            username: None,
        }
    }
}
