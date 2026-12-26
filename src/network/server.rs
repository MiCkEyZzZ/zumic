//! TCP server that accepts connections and drives the connection manager.

use std::{io::ErrorKind, sync::Arc, time::Duration};

use anyhow::{Context, Result};
use tokio::{net::TcpListener, signal, sync::oneshot, task::JoinHandle};
use tracing::{error, info, warn};

use crate::{
    network::{
        banner,
        connection::{ConnectionConfig, ConnectionManager},
    },
    StorageEngine,
};

/// Server configuration.
///
/// Defines the listen address, connection settings, and graceful shutdown
/// timeout.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Address and port to listen on.
    pub listen_address: std::net::SocketAddr,

    /// Connection settings (timeouts, limits, buffers).
    pub connection_config: ConnectionConfig,

    /// Graceful shutdown timeout in seconds.
    pub shutdown_timeout: Duration,
}

/// Main TCP server.
pub struct Server {
    /// Server configuration.
    config: ServerConfig,

    /// Shared connection manager.
    connection_manager: Arc<ConnectionManager>,

    /// Storage engine shared with connections.
    engine: Arc<StorageEngine>,

    /// Shutdown signal sender, present while the server is running.
    shutdown_tx: Option<oneshot::Sender<()>>,

    /// Server task handle, present while the server is running.
    handle: Option<JoinHandle<Result<()>>>,
}

/// Connection statistics.
#[derive(Debug, Clone)]
pub struct ConnectionStats {
    /// Number of active connections.
    pub active_connections: usize,
}

impl Server {
    /// Creates a server with the given configuration and storage engine.
    pub fn new(
        config: ServerConfig,
        engine: Arc<StorageEngine>,
    ) -> Self {
        let connection_manager = Arc::new(ConnectionManager::new(config.connection_config.clone()));

        Self {
            config,
            connection_manager,
            engine,
            shutdown_tx: None,
            handle: None,
        }
    }

    /// Starts the server and begins accepting incoming connections.
    ///
    /// Expects a [`LocalSet`] or a current-thread runtime.
    ///
    /// # Errors
    ///
    /// - Returns an error if binding the listen address fails or the server
    ///   loop exits with an error.
    pub async fn start(&mut self) -> Result<()> {
        let listener = TcpListener::bind(self.config.listen_address)
            .await
            .context("Failed to bind to address")?;

        // The listener is bound: it is now safe to report readiness.
        banner::print_startup_log();

        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        self.shutdown_tx = Some(shutdown_tx);

        Self::run_server(
            listener,
            self.connection_manager.clone(),
            self.engine.clone(),
            shutdown_rx,
            self.config.shutdown_timeout,
        )
        .await
    }

    /// Stops the server gracefully, waiting for active connections up to the
    /// configured timeout.
    ///
    /// # Errors
    ///
    /// - Returns an error if the server task panicked or reported a failure.
    pub async fn shutdown(&mut self) -> Result<()> {
        info!("Initiating server shutdown...");

        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }

        if let Some(handle) = self.handle.take() {
            match handle.await {
                Ok(result) => result,
                Err(e) => {
                    error!("Server task panicked: {e}");

                    Err(e.into())
                }
            }
        } else {
            Ok(())
        }
    }

    /// Returns the current connection statistics.
    #[must_use]
    pub fn connection_stats(&self) -> ConnectionStats {
        ConnectionStats {
            active_connections: self.connection_manager.active_connections(),
        }
    }

    #[allow(clippy::too_many_lines)]
    /// Main server loop: accepts connections and handles shutdown signals.
    async fn run_server(
        listener: TcpListener,
        connection_manager: Arc<ConnectionManager>,
        engine: Arc<StorageEngine>,
        mut shutdown_rx: oneshot::Receiver<()>,
        shutdown_timeout: Duration,
    ) -> Result<()> {
        let mut connection_tasks: Vec<JoinHandle<()>> = Vec::new();
        // Prepare signal handlers up front on Unix.
        #[cfg(unix)]
        let mut term_signal = signal::unix::signal(signal::unix::SignalKind::terminate())
            .context("failed to create SIGTERM handler")?;
        #[cfg(unix)]
        let mut int_signal = signal::unix::signal(signal::unix::SignalKind::interrupt())
            .context("failed to create SIGINT handler")?;

        // Main accept loop.
        #[cfg(unix)]
        loop {
            tokio::select! {
                accept_result = listener.accept() => {
                    match accept_result {
                        Ok((socket, addr)) => {
                            info!("Accepting connection from {addr}");

                            let manager = connection_manager.clone();
                            let eng = engine.clone();

                            let task = tokio::task::spawn_local(async move {
                                if let Err(e) = manager.handle_connection(socket, addr, eng).await {
                                    match e.downcast_ref::<std::io::Error>() {
                                        Some(io_err) if Server::is_expected_error(io_err) => {
                                            tracing::debug!("Connection from {addr} ended: {e}");
                                        }
                                        _ => {
                                            error!("Unexpected error handling connection from {addr}: {e}");
                                        }
                                    }
                                }
                            });

                            connection_tasks.push(task);
                            connection_tasks.retain(|task| !task.is_finished());
                        }
                        Err(e) => {
                            error!("Failed to accept connection: {e}");
                            if Server::is_critical_accept_error(&e) {
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                }

                _ = &mut shutdown_rx => {
                    info!("Received shutdown signal, stopping server...");
                    break;
                }

                // Unix signals (prepared above).
                _ = term_signal.recv() => {
                    info!("Received SIGTERM, initiating graceful shutdown...");
                    break;
                }

                _ = int_signal.recv() => {
                    info!("Received SIGINT, initiating graceful shutdown...");
                    break;
                }
            }
        }

        #[cfg(not(unix))]
        loop {
            tokio::select! {
                accept_result = listener.accept() => {
                    match accept_result {
                        Ok((socket, addr)) => {
                            info!("Accepting connection from {addr}");

                            let manager = connection_manager.clone();
                            let eng = engine.clone();

                            let task = tokio::spawn(async move {
                                if let Err(e) = manager.handle_connection(socket, addr, eng).await {
                                    match e.downcast_ref::<std::io::Error>() {
                                        Some(io_err) if Server::is_expected_error(io_err) => {
                                            tracing::debug!("Connection from {addr} ended: {e}");
                                        }
                                        _ => {
                                            error!("Unexpected error handling connection from {addr}: {e}");
                                        }
                                    }
                                }
                            });

                            connection_tasks.push(task);
                            connection_tasks.retain(|task| !task.is_finished());
                        }
                        Err(e) => {
                            error!("Failed to accept connection: {e}");
                            if Server::is_critical_accept_error(&e) {
                                tokio::time::sleep(Duration::from_millis(100)).await;
                            }
                        }
                    }
                }

                _ = &mut shutdown_rx => {
                    info!("Received shutdown signal, stopping server...");
                    break;
                }
            }
        }

        // Graceful shutdown
        info!("Stopping server, waiting for active connections to finish...");

        let () = connection_manager.shutdown();

        if let Err(e) = connection_manager.wait_for_shutdown(shutdown_timeout).await {
            warn!("Not all connections finished gracefully: {e}");
        }

        for task in connection_tasks {
            if !task.is_finished() {
                let _ = tokio::time::timeout(Duration::from_secs(1), task).await;
            }
        }

        info!("Server shutdown completed");

        Ok(())
    }

    /// Returns `true` for expected connection-close errors.
    fn is_expected_error(error: &std::io::Error) -> bool {
        matches!(
            error.kind(),
            ErrorKind::UnexpectedEof
                | ErrorKind::BrokenPipe
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::TimedOut
        )
    }

    /// Returns `true` for critical `accept` errors.
    fn is_critical_accept_error(error: &std::io::Error) -> bool {
        matches!(
            error.kind(),
            ErrorKind::AddrInUse | ErrorKind::AddrNotAvailable | ErrorKind::PermissionDenied
        )
    }
}

impl Default for ServerConfig {
    /// Returns the default server configuration.
    fn default() -> Self {
        Self {
            listen_address: "127.0.0.1:6174".parse().unwrap(),
            connection_config: ConnectionConfig::default(),
            shutdown_timeout: Duration::from_secs(30),
        }
    }
}

/// Legacy helper kept for compatibility; handles a connection manually.
///
/// TODO: remove once `Server` is fully adopted.
///
/// # Errors
///
/// # Panics
#[deprecated(since = "0.6.0", note = "Use Server struct instead")]
pub async fn handle_connection(
    socket: tokio::net::TcpStream,
    engine: Arc<StorageEngine>,
) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    use crate::{Sds, Value};

    let mut lines = BufReader::new(socket).lines();

    loop {
        let line_opt = match lines.next_line().await {
            Ok(Some(line)) => Some(line),
            Ok(None) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::InvalidData | ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe
                ) =>
            {
                break
            }
            Err(e) => return Err(e.into()),
        };

        let line = line_opt.unwrap();
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }

        let response = match parts[0] {
            "SET" if parts.len() == 3 => {
                let k = Sds::from(parts[1].as_bytes());
                let v = Value::Str(Sds::from(parts[2].as_bytes()));

                engine
                    .set(&k, v)
                    .map_or("-ERR set failed\r\n".to_string(), |()| {
                        "+OK\r\n".to_string()
                    })
            }
            "GET" if parts.len() == 2 => {
                let k = Sds::from(parts[1].as_bytes());

                match engine.get(&k) {
                    Ok(Some(Value::Str(s))) => String::from_utf8(s.to_vec())
                        .map_or("-ERR utf8\r\n".to_string(), |s| format!("+{s}\r\n")),
                    Ok(Some(_)) => "-ERR unsupported type\r\n".to_string(),
                    Ok(None) => "$-1\r\n".to_string(),
                    Err(_) => "-ERR get failed\r\n".to_string(),
                }
            }
            "DEL" if parts.len() == 2 => {
                let k = Sds::from(parts[1].as_bytes());
                match engine.del(&k) {
                    Ok(true) => ":1\r\n".to_string(),
                    Ok(false) => ":0\r\n".to_string(),
                    Err(_) => "-ERR del failed\r\n".to_string(),
                }
            }
            _ => "-ERR unknown command\r\n".to_string(),
        };

        let socket = lines.get_mut();
        socket.write_all(response.as_bytes()).await?;
    }

    Ok(())
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
#[allow(clippy::arc_with_non_send_sync)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use std::{net::SocketAddr, sync::Arc};

    use anyhow::Result;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        sync::oneshot,
        task::LocalSet,
        time::{sleep, timeout, Duration},
    };

    use super::*;
    use crate::InMemoryStore;

    #[tokio::test(flavor = "current_thread")]
    async fn test_server_accepts_connection_and_handles_ping_quit() -> Result<()> {
        // Build the listener manually and pass it to `run_server`.
        let conn_cfg = ConnectionConfig {
            read_timeout: Duration::from_secs(5),
            write_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_mins(1),
            ..ConnectionConfig::default()
        };

        // Engine and manager.
        let engine = Arc::new(StorageEngine::Memory(InMemoryStore::new()));
        let manager = Arc::new(ConnectionManager::new(conn_cfg.clone()));
        // Listener on a free port.
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let local_addr: SocketAddr = listener.local_addr()?;
        // Oneshot channel used to stop the server.
        let (tx, rx) = oneshot::channel::<()>();
        // LocalSet for `spawn_local`, required by `run_server` on Unix.
        let local = LocalSet::new();

        local
            .run_until(async move {
                // Run the server as a local task.
                let server_task = tokio::task::spawn_local(async move {
                    // Calls `run_server`; returns `Ok(())` after shutdown.
                    Server::run_server(
                        listener,
                        manager.clone(),
                        engine.clone(),
                        rx,
                        Duration::from_secs(5),
                    )
                    .await
                    .expect("run_server failed");
                });

                // Short pause so the server can start listening.
                sleep(Duration::from_millis(20)).await;

                // Client: connect and check PING/QUIT.
                let client_task = async move {
                    let mut stream = TcpStream::connect(local_addr).await?;
                    // PING
                    stream.write_all(b"PING\r\n").await?;
                    let mut buf = vec![0u8; 128];
                    // Wait for a reply with a timeout so the test cannot hang.
                    let n = timeout(Duration::from_secs(2), stream.read(&mut buf)).await??;
                    let got = String::from_utf8_lossy(&buf[..n]).to_string();

                    assert!(got.contains("+PONG"), "expected +PONG, got: {got:?}");

                    // QUIT
                    stream.write_all(b"QUIT\r\n").await?;

                    let n = timeout(Duration::from_secs(2), stream.read(&mut buf)).await??;
                    let got = String::from_utf8_lossy(&buf[..n]).to_string();

                    assert!(got.contains("+OK"), "expected +OK, got: {got:?}");

                    Ok::<(), anyhow::Error>(())
                };

                // Run the client task in the same thread.
                client_task.await.expect("client task failed");

                // After the client finishes, send shutdown to the server.
                let _ = tx.send(());

                // Wait for the server task to finish.
                server_task.await.expect("server task panicked");

                Ok::<(), anyhow::Error>(())
            })
            .await?;

        Ok(())
    }

    #[tokio::test(flavor = "current_thread")]
    async fn test_server_shutdown_via_channel() -> Result<()> {
        let conn_cfg = ConnectionConfig::default();
        let engine = Arc::new(StorageEngine::Memory(InMemoryStore::new()));
        let manager = Arc::new(ConnectionManager::new(conn_cfg.clone()));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let (tx, rx) = oneshot::channel::<()>();
        let local = LocalSet::new();

        local
            .run_until(async move {
                // Run the server locally.
                let server_task = tokio::task::spawn_local(async move {
                    Server::run_server(listener, manager, engine, rx, Duration::from_secs(2))
                        .await
                        .expect("run_server failed");
                });

                // Wait briefly, then send shutdown.
                sleep(Duration::from_millis(50)).await;

                let _ = tx.send(());

                // Wait for the server to terminate cleanly.
                server_task.await.expect("server task panicked");

                Ok::<(), anyhow::Error>(())
            })
            .await?;

        Ok(())
    }
}
