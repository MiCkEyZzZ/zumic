use std::{net::SocketAddr, time::Duration};

use tracing::{debug, info};
use zumic_error::{ClientError, ZumicResult as ClientResult};

use crate::{
    client::ClientConnection,
    zsp::{Command, Response},
    Value,
};

/// Конфигурация клиента.
#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Таймаут подключения
    pub connect_timeout: Duration,

    /// Таймаут чтения
    pub read_timeout: Duration,

    /// Таймаут записи
    pub write_timeout: Duration,

    /// Пароль для аутентификации (опционально)
    pub password: Option<String>,

    /// Имя пользователя для аутентификации (опционально)
    pub username: Option<String>,
}

/// Клиент Zumic
///
/// Высокоуровневый интерфейс для взаимодействия с сервером Zumic.
/// Предоставляет удобные методы для выполнения команд.
pub struct ZumicClient {
    connection: ClientConnection,
    config: ClientConfig,
    authenticated: bool,
}

impl ZumicClient {
    /// Подключается к серверу Zumic
    ///
    /// # Errors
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

    /// Аутентификация на сервере
    ///
    /// # Errors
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
            Response::Error(msg) => Err(ClientError::AuthenticationFailed {
                reason: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// Проверка соединения (PING).
    ///
    /// # Errors
    pub async fn ping(&mut self) -> ClientResult<bool> {
        debug!("Sending PING");

        let response = self.connection.execute_command(&Command::Ping).await?;

        match response {
            Response::Ok => Ok(true),
            Response::String(ref s) if s == "PONG" => Ok(true),
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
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
            Response::Error(msg) => Err(ClientError::ServerError {
                message: msg.to_string(),
            }
            .into()),
            _ => Err(ClientError::UnexpectedResponse.into()),
        }
    }

    /// # Errors
    pub async fn execute(
        &mut self,
        command: Command,
    ) -> ClientResult<Response> {
        debug!("Executing command: {command:?}");
        self.connection.execute_command(&command).await
    }

    #[must_use]
    pub fn server_addr(&self) -> SocketAddr {
        self.connection.server_addr()
    }

    #[must_use]
    pub fn is_authenticated(&self) -> bool {
        self.authenticated
    }

    /// # Errors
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
