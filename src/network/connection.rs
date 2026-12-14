//! Connection management and per-connection request handling.
//!
//! [`ConnectionManager`] enforces connection limits and tracks IP usage, while
//! [`ConnectionHandler`] drives a single client through text and ZSP protocols.

use std::{
    borrow::Cow,
    collections::HashMap,
    io::ErrorKind,
    net::SocketAddr,
    sync::{
        atomic::{AtomicU32, AtomicUsize, Ordering},
        Arc, RwLock,
    },
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader},
    net::{tcp::OwnedWriteHalf, TcpStream},
    select,
    sync::Semaphore,
    time::{sleep, timeout, Instant},
};
use tracing::{debug, error, info, trace, warn};

use crate::{
    command::server::record_command_processed,
    logging::slow_log::SlowQueryTracker,
    network::{
        connection_registry::ConnectionRegistry,
        connection_state::{ConnectionInfo, ConnectionState},
    },
    zsp::{
        error::VersionError,
        version::{is_hello_frame, Hello, ProtocolContext, ProtocolState, ServerCaps},
        ZspDecoder, ZspEncoder, ZspFrame,
    },
    Sds, StorageEngine, Value,
};

/// Connection processing configuration.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// Maximum number of concurrent connections.
    pub max_connections: usize,

    /// Maximum number of connections from a single IP.
    pub max_connections_per_ip: usize,

    /// Idle timeout.
    pub idle_timeout: Duration,

    /// Command read timeout.
    pub read_timeout: Duration,

    /// Response write timeout.
    pub write_timeout: Duration,

    /// Read buffer size.
    pub read_buffer_size: usize,

    /// Protocol version and features this server is willing to negotiate.
    pub server_caps: ServerCaps,
}

/// Connection manager.
#[derive(Debug)]
pub struct ConnectionManager {
    /// Connection processing configuration.
    config: ConnectionConfig,

    /// Semaphore bounding the number of concurrent connections.
    connection_semaphore: Arc<Semaphore>,

    /// Per-IP connection counters.
    ip_connections: Arc<RwLock<HashMap<std::net::IpAddr, AtomicU32>>>,

    /// Number of active connections.
    active_connections: Arc<AtomicUsize>,

    /// Broadcast signal used to trigger graceful shutdown.
    shutdown_signal: Arc<tokio::sync::Notify>,

    /// Registry of active connections.
    registry: Arc<ConnectionRegistry>,
}

/// Handler for a single connection.
pub struct ConnectionHandler {
    /// Unique connection ID.
    connection_id: u32,

    /// Buffered read half of the socket.
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,

    /// Write half of the socket.
    writer: OwnedWriteHalf,

    /// Client address.
    addr: SocketAddr,

    /// Storage engine used to execute commands.
    engine: Arc<StorageEngine>,

    /// Connection processing configuration.
    config: ConnectionConfig,

    /// Broadcast signal used to trigger graceful shutdown.
    shutdown_signal: Arc<tokio::sync::Notify>,

    /// Time of the last activity.
    last_activity: Instant,

    /// Incremental ZSP frame decoder.
    decoder: ZspDecoder<'static>,

    /// Buffered bytes waiting to be decoded.
    recv_buf: Vec<u8>,

    /// Shared connection information.
    connection_info: Arc<ConnectionInfo>,

    protocol: ProtocolState,
}

/// Per-connection processing context.
struct ProcessContext<'a> {
    /// Storage engine used to execute commands.
    engine: &'a Arc<StorageEngine>,

    /// Connection processing configuration.
    config: &'a ConnectionConfig,

    /// Shared connection information.
    connection_info: &'a Arc<ConnectionInfo>,

    /// Unique connection ID.
    connection_id: u32,

    /// Client address.
    addr: SocketAddr,
}

impl ConnectionManager {
    /// Creates a connection manager from the supplied configuration.
    #[must_use]
    pub fn new(config: ConnectionConfig) -> Self {
        Self {
            connection_semaphore: Arc::new(Semaphore::new(config.max_connections)),
            config,
            ip_connections: Arc::new(RwLock::new(HashMap::new())),
            active_connections: Arc::new(AtomicUsize::new(0)),
            shutdown_signal: Arc::new(tokio::sync::Notify::new()),
            registry: Arc::new(ConnectionRegistry::new()),
        }
    }

    /// Returns the number of active connections.
    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::Relaxed)
    }

    /// Returns the shared connection registry.
    #[must_use]
    pub const fn registry(&self) -> &Arc<ConnectionRegistry> {
        &self.registry
    }

    /// Requests a graceful shutdown of all connections.
    pub fn shutdown(&self) {
        info!("Initiating graceful shutdown for connection manager");

        self.shutdown_signal.notify_waiters();
    }

    /// Waits until all active connections close or the timeout elapses.
    ///
    /// # Errors
    ///
    /// - Returns an error when the timeout is exceeded before all connections
    ///   have closed.
    pub async fn wait_for_shutdown(
        &self,
        timeout_duration: Duration,
    ) -> Result<()> {
        let start = Instant::now();

        while self.active_connections() > 0 {
            if start.elapsed() > timeout_duration {
                warn!(
                    "Shutdown timeout reached with {} active connections",
                    self.active_connections()
                );

                return Err(anyhow!("Shutdown timeout exceeded"));
            }

            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        info!("All connections closed gracefully");

        Ok(())
    }

    /// Registers and runs a single accepted connection.
    ///
    /// # Errors
    ///
    /// - Returns an error if the connection limit is reached, the semaphore
    ///   cannot be acquired, or connection handling fails.
    pub async fn handle_connection(
        &self,
        socket: TcpStream,
        addr: SocketAddr,
        engine: Arc<StorageEngine>,
    ) -> Result<()> {
        self.can_accept_connection(addr)
            .context("Connection limit check failed")?;

        let _permit = self
            .connection_semaphore
            .acquire()
            .await
            .context("Failed to acquire connection semaphore")?;
        let (connection_id, connection_info) = self.registry.register(addr);

        self.increment_ip_connections(addr);

        let connection_count = self.active_connections.fetch_add(1, Ordering::Relaxed) + 1;

        info!(
            "Connection {} established from {} (active: {})",
            connection_id, addr, connection_count
        );

        let handler = ConnectionHandler::new(
            connection_id,
            socket,
            addr,
            engine,
            self.config.clone(),
            self.shutdown_signal.clone(),
            connection_info,
        );
        let result = handler.run().await;

        self.registry.unregister(connection_id);
        self.decrement_ip_connections(addr);

        let remaining = self.active_connections.fetch_sub(1, Ordering::Relaxed) - 1;

        match &result {
            Ok(()) => debug!(
                "Connection {} from {} closed gracefully (remaining: {})",
                connection_id, addr, remaining
            ),
            Err(e) => error!(
                "Connection {} from {} closed with error: {} (remaining: {})",
                connection_id, addr, e, remaining
            ),
        }

        result
    }

    /// Checks connection limits for the given peer address.
    ///
    /// # Errors
    ///
    /// - Returns an error when the global or per-IP connection limit is
    ///   exceeded.
    fn can_accept_connection(
        &self,
        addr: SocketAddr,
    ) -> Result<()> {
        if self.connection_semaphore.available_permits() == 0 {
            return Err(anyhow!("Maximum connections limit reached"));
        }

        let ip = addr.ip();
        let ip_connections = self.ip_connections.read().unwrap();

        if let Some(counter) = ip_connections.get(&ip) {
            if counter.load(Ordering::Relaxed) >= self.config.max_connections_per_ip as u32 {
                return Err(anyhow!("Too many connections from IP: {ip}"));
            }
        }

        Ok(())
    }

    /// Increments the connection counter for the peer IP.
    fn increment_ip_connections(
        &self,
        addr: SocketAddr,
    ) {
        let ip = addr.ip();
        let mut map = self.ip_connections.write().unwrap();

        map.entry(ip)
            .or_insert_with(|| AtomicU32::new(0))
            .fetch_add(1, Ordering::Relaxed);
    }

    /// Decrements the connection counter for the peer IP.
    fn decrement_ip_connections(
        &self,
        addr: SocketAddr,
    ) {
        let ip = addr.ip();
        let mut map = self.ip_connections.write().unwrap();

        if let Some(counter) = map.get(&ip) {
            let new = counter.fetch_sub(1, Ordering::Relaxed).saturating_sub(1);

            if new == 0 {
                map.remove(&ip);
            }
        }
    }
}

impl ConnectionHandler {
    /// Creates a handler by splitting the socket into read and write halves.
    fn new(
        connection_id: u32,
        socket: TcpStream,
        addr: SocketAddr,
        engine: Arc<StorageEngine>,
        config: ConnectionConfig,
        shutdown_signal: Arc<tokio::sync::Notify>,
        connection_info: Arc<ConnectionInfo>,
    ) -> Self {
        let (read_half, write_half) = socket.into_split();
        let reader = BufReader::with_capacity(config.read_buffer_size, read_half);

        connection_info.set_state(ConnectionState::Idle);

        Self {
            connection_id,
            reader,
            writer: write_half,
            addr,
            engine,
            config,
            shutdown_signal,
            last_activity: Instant::now(),
            decoder: ZspDecoder::new(),
            recv_buf: Vec::new(),
            connection_info,
            protocol: ProtocolState::new(),
        }
    }

    /// Runs the connection read loop until shutdown, timeout, or error.
    async fn run(mut self) -> Result<()> {
        let connection_id = self.connection_id;
        let addr = self.addr;
        let shutdown = self.shutdown_signal.clone();
        let mut last_activity = self.last_activity;
        let ctx = ProcessContext {
            engine: &self.engine,
            config: &self.config,
            connection_info: &self.connection_info,
            connection_id,
            addr,
        };
        let mut tmp = vec![0u8; self.config.read_buffer_size];

        loop {
            select! {
                () = shutdown.notified() => {
                    info!("Connection {} ({}): Received shutdown signal", connection_id, addr);
                    ctx.connection_info.set_state(ConnectionState::Closing);
                    Self::send_response(&mut self.writer, "-ERR Server shutting down\r\n", ctx.config.write_timeout).await?;
                    break;
                }

                () = sleep(ctx.config.idle_timeout) => {
                    if last_activity.elapsed() >= ctx.config.idle_timeout {
                        warn!("Connection {} ({}): Idle timeout", connection_id, addr);
                        ctx.connection_info.set_state(ConnectionState::Closing);
                        Self::send_response(&mut self.writer, "-ERR Connection idle timeout\r\n", ctx.config.write_timeout).await?;
                        break;
                    }
                }

                read_res = timeout(ctx.config.read_timeout, self.reader.read(&mut tmp)) => {
                    match read_res {
                        Ok(Ok(0)) => {
                            debug!("Connection {} ({}): Client closed connection", connection_id, addr);
                            ctx.connection_info.set_state(ConnectionState::Closing);
                            break;
                        }
                        Ok(Ok(n)) => {
                            last_activity = Instant::now();
                            ctx.connection_info.update_activity();
                            self.recv_buf.extend_from_slice(&tmp[..n]);

                            if let Err(e) = Self::process_buffer(
                                &mut self.recv_buf,
                                &mut self.decoder,
                                &mut self.writer,
                                &mut self.protocol,
                                &ctx,
                                n as u64,
                            ).await {
                                error!("Connection {} ({}): Processing error: {}", connection_id, addr, e);
                                ctx.connection_info.record_error();
                                ctx.connection_info.set_state(ConnectionState::Closing);
                                break;
                            }

                            // Apply a freshly negotiated protocol to the decoder.
                            self.decoder.set_context(self.protocol.ctx);

                            if self.protocol.should_close {
                                debug!(
                                    "Connection {} ({}): Closing after protocol negotiation failure",
                                    connection_id, addr
                                );
                                ctx.connection_info.set_state(ConnectionState::Closing);
                                break;
                            }
                        }
                        Ok(Err(e)) => {
                            if e.kind() == ErrorKind::InvalidData {
                                warn!("Connection {} ({}): Ignoring invalid UTF-8", connection_id, addr);
                                continue;
                            }
                            if Self::is_recoverable_error(&e) {
                                debug!("Connection {} ({}): Recoverable error: {}", connection_id, addr, e);
                                ctx.connection_info.set_state(ConnectionState::Closing);
                                break;
                            }

                            error!("Connection {} ({}): Fatal read error: {}", connection_id, addr, e);

                            ctx.connection_info.record_error();
                            ctx.connection_info.set_state(ConnectionState::Closing);

                            return Err(e.into());
                        }
                        Err(_) => {
                            warn!("Connection {} ({}): Read timeout", connection_id, addr);
                            ctx.connection_info.record_error();
                            let _ = Self::send_response(&mut self.writer, "-ERR Read timeout\r\n", ctx.config.write_timeout).await;
                            ctx.connection_info.set_state(ConnectionState::Closing);
                            break;
                        }
                    }
                }
            }
        }

        Self::graceful_close(connection_id, self.writer).await
    }

    /// Main buffer dispatcher: detects the protocol and routes it into the
    /// unified ZSP pipeline.
    async fn process_buffer(
        recv_buf: &mut Vec<u8>,
        decoder: &mut ZspDecoder<'static>,
        writer: &mut OwnedWriteHalf,
        proto: &mut ProtocolState,
        ctx: &ProcessContext<'_>,
        bytes_received: u64,
    ) -> Result<()> {
        if recv_buf.is_empty() {
            return Ok(());
        }

        let first = recv_buf[0];
        let is_zsp = matches!(
            first,
            b'+' | b'-' | b':' | b',' | b'#' | b'$' | b'_' | b'*' | b'%' | b'~' | b'>' | b'^'
        );

        if is_zsp {
            // ZSP protocol (CLI).
            Self::process_zsp_frame(recv_buf, decoder, writer, proto, ctx, bytes_received).await
        } else {
            // Text protocol (nc/telnet).
            // Convert the text to a ZspFrame and reuse the same pipeline.
            Self::process_text_line(recv_buf, writer, proto, ctx, bytes_received).await
        }
    }

    /// Reads one text line, converts it to a `ZspFrame`, and passes it to
    /// `handle_zsp_frame`, the same handler used by the CLI.
    async fn process_text_line(
        recv_buf: &mut Vec<u8>,
        writer: &mut OwnedWriteHalf,
        proto: &mut ProtocolState,
        ctx: &ProcessContext<'_>,
        bytes_received: u64,
    ) -> Result<()> {
        let Some(pos) = recv_buf.iter().position(|&b| b == b'\n') else {
            // The line is not complete yet; wait for more data.
            return Ok(());
        };

        let line_bytes = recv_buf.drain(..=pos).collect::<Vec<u8>>();
        let line = String::from_utf8_lossy(&line_bytes);
        let trimmed = line.trim();

        trace!(
            "Connection {} ({}): text command: {:?}",
            ctx.connection_id,
            ctx.addr,
            trimmed
        );

        ctx.connection_info.set_state(ConnectionState::Processing);

        // Empty line is a transport no-op.
        if trimmed.is_empty() {
            ctx.connection_info.set_state(ConnectionState::Idle);
            return Ok(());
        }

        // Convert all other commands to a ZspFrame and run them through the
        // same unified pipeline.
        if let Some(frame) = Self::text_to_zsp_frame(trimmed) {
            if let Err(e) = Self::handle_zsp_frame(
                ctx.engine,
                frame,
                writer,
                ctx.config,
                ctx.connection_info,
                proto,
                bytes_received,
            )
            .await
            {
                error!(
                    "Connection {} ({}): text command error: {}",
                    ctx.connection_id, ctx.addr, e
                );
                ctx.connection_info.record_error();
            }

            if proto.should_close {
                return Ok(());
            }
        } else {
            Self::send_response(writer, "-ERR Unknown command\r\n", ctx.config.write_timeout)
                .await?;
            ctx.connection_info.record_error();
        }

        ctx.connection_info.set_state(ConnectionState::Idle);

        Ok(())
    }

    /// Converts a text line such as `SET key value` into
    /// `ZspFrame::Array([SimpleString("SET"), SimpleString("key"), ...])`.
    ///
    /// Returns `None` only when the line is empty after trimming.
    fn text_to_zsp_frame(line: &str) -> Option<ZspFrame<'static>> {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.is_empty() {
            return None;
        }

        let frames = parts
            .into_iter()
            .map(|p| ZspFrame::SimpleString(Cow::Owned(p.to_string())))
            .collect();

        Some(ZspFrame::Array(frames))
    }

    /// Decodes and executes one ZSP frame from the receive buffer.
    async fn process_zsp_frame(
        recv_buf: &mut Vec<u8>,
        decoder: &mut ZspDecoder<'static>,
        writer: &mut OwnedWriteHalf,
        proto: &mut ProtocolState,
        ctx: &ProcessContext<'_>,
        bytes_received: u64,
    ) -> Result<()> {
        let boxed = recv_buf.clone().into_boxed_slice();
        let total = boxed.len();
        let leaked: &'static mut [u8] = Box::leak(boxed);
        let mut slice: &'static [u8] = leaked;

        match decoder.decode(&mut slice) {
            Ok(Some(frame)) => {
                let consumed = total - slice.len();

                recv_buf.drain(..consumed);
                ctx.connection_info.set_state(ConnectionState::Processing);

                if let Err(e) = Self::handle_zsp_frame(
                    ctx.engine,
                    frame,
                    writer,
                    ctx.config,
                    ctx.connection_info,
                    proto,
                    bytes_received,
                )
                .await
                {
                    error!(
                        "Connection {} ({}): ZSP handling error: {}",
                        ctx.connection_id, ctx.addr, e
                    );
                    ctx.connection_info.record_error();
                }

                if !proto.should_close {
                    ctx.connection_info.set_state(ConnectionState::Idle);
                }
            }
            Ok(None) => {
                // Incomplete frame; wait for more data.
            }
            Err(e) => {
                error!(
                    "Connection {} ({}): ZSP decode error: {}",
                    ctx.connection_id, ctx.addr, e
                );

                ctx.connection_info.record_error();

                let err_frame = ZspFrame::FrameError(format!("ERR zsp decode: {e}"));
                Self::send_zsp_frame(writer, ctx.config, &err_frame, proto.ctx).await?;
            }
        }

        Ok(())
    }

    /// Single command execution point for both protocols. Called from both
    /// the text and ZSP paths.
    async fn handle_zsp_frame(
        engine: &Arc<StorageEngine>,
        frame: ZspFrame<'static>,
        writer: &mut OwnedWriteHalf,
        config: &ConnectionConfig,
        connection_info: &Arc<ConnectionInfo>,
        proto: &mut ProtocolState,
        bytes_received: u64,
    ) -> Result<()> {
        use crate::network::zsp::protocol::parser::parse_command;

        if is_hello_frame(&frame) {
            return Self::handle_hello(
                &frame,
                writer,
                config,
                connection_info,
                proto,
                bytes_received,
            )
            .await;
        }

        if Self::is_quit_frame(&frame) {
            proto.hello_allowed = false;

            let bytes_sent = Self::send_zsp_frame(
                writer,
                config,
                &ZspFrame::SimpleString(Cow::Borrowed("OK")),
                proto.ctx,
            )
            .await?;

            connection_info.record_command(bytes_received, bytes_sent);
            proto.should_close = true;

            return Ok(());
        }

        proto.hello_allowed = false;

        match parse_command(frame) {
            Ok(store_cmd) => {
                record_command_processed();

                match execute_store_command(engine, store_cmd) {
                    Ok(resp_frame) => {
                        let bytes_sent =
                            Self::send_zsp_frame(writer, config, &resp_frame, proto.ctx).await?;
                        connection_info.record_command(bytes_received, bytes_sent);
                    }
                    Err(e) => {
                        connection_info.record_error();
                        let err_frame = ZspFrame::FrameError(format!("ERR exec: {e}"));
                        let bytes_sent =
                            Self::send_zsp_frame(writer, config, &err_frame, proto.ctx).await?;
                        connection_info.record_command(bytes_received, bytes_sent);
                    }
                }
            }
            Err(e) => {
                connection_info.record_error();
                let err_frame = ZspFrame::FrameError(format!("ERR parse: {e}"));
                let bytes_sent =
                    Self::send_zsp_frame(writer, config, &err_frame, proto.ctx).await?;
                connection_info.record_command(bytes_received, bytes_sent);
            }
        }

        Ok(())
    }

    /// Handles `HELLO <min> <max> [features]`.
    ///
    /// A connection may negotiate exactly once, before its first regular
    /// command. A malformed, late or duplicate `HELLO` is answered with a
    /// `NOPROTO` error and closes the connection.
    async fn handle_hello(
        frame: &ZspFrame<'static>,
        writer: &mut OwnedWriteHalf,
        config: &ConnectionConfig,
        connection_info: &Arc<ConnectionInfo>,
        proto: &mut ProtocolState,
        bytes_received: u64,
    ) -> Result<()> {
        if !proto.hello_allowed {
            connection_info.record_error();

            let err = VersionError::Rejected(
                "HELLO is only allowed once, before the first command".into(),
            );
            Self::send_zsp_frame(writer, config, &err.to_frame(), proto.ctx).await?;

            proto.should_close = true;
            return Ok(());
        }

        let negotiated =
            match Hello::from_frame(frame).and_then(|hello| config.server_caps.negotiate(hello)) {
                Ok(negotiated) => negotiated,
                Err(e) => {
                    connection_info.record_error();
                    Self::send_zsp_frame(writer, config, &e.to_frame(), proto.ctx).await?;

                    proto.should_close = true;
                    return Ok(());
                }
            };

        proto.ctx = negotiated;
        proto.hello_allowed = false;

        debug!(
            "HELLO negotiated: version: {}, features {:#b}",
            negotiated.version(),
            negotiated.features().bits()
        );

        let bytes_sent =
            Self::send_zsp_frame(writer, config, &negotiated.to_reply_frame(), negotiated).await?;

        connection_info.record_command(bytes_received, bytes_sent);

        Ok(())
    }

    /// Encodes `frame` for `ctx` and writes it with the configured timeout.
    ///
    /// # Errors
    ///
    /// - Returns an error if the frame cannot be encoded, the write times out,
    ///   or the socket write fails.
    async fn send_zsp_frame(
        writer: &mut OwnedWriteHalf,
        config: &ConnectionConfig,
        frame: &ZspFrame<'_>,
        ctx: ProtocolContext,
    ) -> Result<u64> {
        let encoded = ZspEncoder::encode_with(frame, ctx)
            .map_err(|e| anyhow::anyhow!("Encode error: {e}"))?;
        let bytes_sent = encoded.len() as u64;

        timeout(config.write_timeout, writer.write_all(&encoded))
            .await
            .context("Write timeout")??;
        timeout(config.write_timeout, writer.flush())
            .await
            .context("Write timeout")??;

        Ok(bytes_sent)
    }

    /// Writes a raw response with the configured timeout.
    async fn send_response(
        writer: &mut OwnedWriteHalf,
        response: &str,
        write_timeout: Duration,
    ) -> Result<()> {
        timeout(write_timeout, writer.write_all(response.as_bytes()))
            .await
            .context("Write timeout")?
            .context("Failed to write response")
    }

    /// Returns `true` for I/O errors that should end the connection quietly.
    fn is_recoverable_error(error: &std::io::Error) -> bool {
        matches!(
            error.kind(),
            ErrorKind::InvalidData
                | ErrorKind::UnexpectedEof
                | ErrorKind::BrokenPipe
                | ErrorKind::ConnectionReset
                | ErrorKind::ConnectionAborted
                | ErrorKind::TimedOut
        )
    }

    /// Shuts down the write half and logs a graceful close.
    async fn graceful_close(
        connection_id: u32,
        mut writer: OwnedWriteHalf,
    ) -> Result<()> {
        if let Err(e) = writer.shutdown().await {
            if e.kind() != ErrorKind::NotConnected {
                debug!("Connection {}: Error during shutdown: {}", connection_id, e);
            }
        }
        debug!("Connection {} closed gracefully", connection_id);
        Ok(())
    }
}

impl ConnectionHandler {
    fn is_quit_frame(frame: &ZspFrame<'_>) -> bool {
        matches!(
            frame,
            ZspFrame::Array(items)
                if items.len() == 1
                    && (matches!(items.first(), Some(ZspFrame::SimpleString(cmd)) if cmd.eq_ignore_ascii_case("QUIT"))
                        || matches!(items.first(), Some(ZspFrame::BulkString(Some(cmd))) if cmd.eq_ignore_ascii_case(b"QUIT")))
        )
    }
}

impl Default for ConnectionConfig {
    /// Returns the default connection configuration.
    fn default() -> Self {
        Self {
            max_connections: 10_000,
            max_connections_per_ip: 100,
            idle_timeout: Duration::from_mins(5),
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(10),
            read_buffer_size: 8192,
            server_caps: ServerCaps::default(),
        }
    }
}

/// Executes a parsed store command against the engine.
fn execute_store_command(
    engine: &Arc<StorageEngine>,
    cmd: crate::StoreCommand,
) -> Result<ZspFrame<'static>, String> {
    let mut tracker = SlowQueryTracker::new(cmd.name());

    if let Some(key) = cmd.key() {
        tracker.with_field("key", String::from_utf8_lossy(key));
    }

    let result = dispatch_store_command(engine, cmd);

    match &result {
        Ok(_) => {
            tracker.with_field("result", "success");
        }
        Err(err) => {
            tracker.with_field("result", "error");
            tracker.with_field("error", err);
        }
    }

    tracker.finish();

    result
}

/// Converts an optional stored [`Value`] into a reply frame.
fn optional_value_to_frame(value: Option<Value>) -> Result<ZspFrame<'static>, String> {
    match value {
        Some(Value::Str(s)) => Ok(ZspFrame::BulkString(Some(s.to_vec()))),
        Some(Value::Int(i)) => Ok(ZspFrame::Integer(i)),
        Some(Value::Float(f)) => Ok(ZspFrame::Float(f)),
        Some(Value::Bool(b)) => Ok(ZspFrame::Bool(b)),
        Some(_) => Err("ERR unsupported value type for GET".into()),
        None => Ok(ZspFrame::BulkString(None)),
    }
}

/// Dispatches a parsed store command to the storage engine.
fn dispatch_store_command(
    engine: &Arc<StorageEngine>,
    cmd: crate::StoreCommand,
) -> Result<ZspFrame<'static>, String> {
    match cmd {
        crate::StoreCommand::Set(c) => engine
            .set(&Sds::from(c.key.as_bytes()), c.value)
            .map(|()| ZspFrame::SimpleString(Cow::Owned("OK".into())))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Get(c) => {
            let value = engine
                .get(&Sds::from(c.key.as_bytes()))
                .map_err(|e| e.to_string())?;
            optional_value_to_frame(value)
        }

        crate::StoreCommand::Del(c) => engine
            .del(&Sds::from(c.key.as_bytes()))
            .map(|deleted| ZspFrame::Integer(i64::from(deleted)))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Incr(c) => engine
            .incr(&Sds::from(c.key.as_bytes()))
            .map(ZspFrame::Integer)
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Incrby(c) => engine
            .incrby(&Sds::from(c.key.as_bytes()), c.increment)
            .map(ZspFrame::Integer)
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Decr(c) => engine
            .decr(&Sds::from(c.key.as_bytes()))
            .map(ZspFrame::Integer)
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Decrby(c) => engine
            .decrby(&Sds::from(c.key.as_bytes()), c.decrement)
            .map(ZspFrame::Integer)
            .map_err(|e| e.to_string()),

        crate::StoreCommand::MSet(c) => {
            for (k, v) in c.entries {
                engine
                    .set(&Sds::from(k.as_bytes()), v)
                    .map_err(|e| e.to_string())?;
            }
            Ok(ZspFrame::SimpleString(Cow::Owned("OK".into())))
        }

        crate::StoreCommand::MGet(c) => {
            let sds_keys: Vec<Sds> = c.keys.iter().map(|k| Sds::from(k.as_bytes())).collect();
            let refs: Vec<&Sds> = sds_keys.iter().collect();
            let vals = engine.mget(&refs).map_err(|e| e.to_string())?;
            let frames = vals
                .into_iter()
                .map(|opt| match opt {
                    Some(Value::Str(s)) => ZspFrame::BulkString(Some(s.to_vec())),
                    Some(Value::Int(i)) => ZspFrame::Integer(i),
                    Some(_) => ZspFrame::FrameError("ERR unsupported type".into()),
                    None => ZspFrame::BulkString(None),
                })
                .collect();

            Ok(ZspFrame::Array(frames))
        }

        crate::StoreCommand::SetNx(c) => {
            let key = Sds::from(c.key.as_bytes());
            let exists = engine.get(&key).map_err(|e| e.to_string())?.is_some();

            if exists {
                Ok(ZspFrame::Integer(0))
            } else {
                engine.set(&key, c.value).map_err(|e| e.to_string())?;
                Ok(ZspFrame::Integer(1))
            }
        }

        crate::StoreCommand::Rename(c) => engine
            .rename(&Sds::from(c.from.as_bytes()), &Sds::from(c.to.as_bytes()))
            .map(|()| ZspFrame::SimpleString(Cow::Owned("OK".into())))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Renamenx(c) => engine
            .renamenx(&Sds::from(c.from.as_bytes()), &Sds::from(c.to.as_bytes()))
            .map(|ok| ZspFrame::Integer(i64::from(ok)))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Auth(_) => {
            // TODO: implement auth
            Ok(ZspFrame::SimpleString(Cow::Owned("OK".into())))
        }

        crate::StoreCommand::Ping(c) => {
            let message = c.message.unwrap_or_else(|| "PONG".to_string());

            Ok(ZspFrame::SimpleString(Cow::Owned(message)))
        }

        crate::StoreCommand::Echo(c) => Ok(ZspFrame::BulkString(Some(c.message.into_bytes()))),

        crate::StoreCommand::Info(c) => {
            let value = c.render(engine).map_err(|e| e.to_string())?;

            ZspFrame::try_from(value)
        }

        crate::StoreCommand::SlowLog(c) => ZspFrame::try_from(c.render()),

        _ => Ok(ZspFrame::FrameError("ERR unsupported command".into())),
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
        time::Duration,
    };

    use super::*;
    use crate::InMemoryStore;

    fn make_handler(
        socket: TcpStream,
        addr: SocketAddr,
        engine: Arc<StorageEngine>,
    ) -> ConnectionHandler {
        let registry = Arc::new(ConnectionRegistry::new());
        let (_, conn_info) = registry.register(addr);
        let shutdown = Arc::new(tokio::sync::Notify::new());
        ConnectionHandler::new(
            1,
            socket,
            addr,
            engine,
            ConnectionConfig {
                read_timeout: Duration::from_secs(5),
                write_timeout: Duration::from_secs(5),
                idle_timeout: Duration::from_hours(1),
                ..Default::default()
            },
            shutdown,
            conn_info,
        )
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::arc_with_non_send_sync)]
    async fn test_text_protocol_ping_quit() -> anyhow::Result<()> {
        let engine = Arc::new(StorageEngine::Memory(InMemoryStore::new()));
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;

        let eng = engine.clone();
        let server = async move {
            let (socket, peer) = listener.accept().await?;

            make_handler(socket, peer, eng).run().await?;

            Ok::<(), anyhow::Error>(())
        };

        let client = async move {
            let mut c = TcpStream::connect(addr).await?;
            let mut buf = vec![0u8; 256];

            // PING
            c.write_all(b"PING\r\n").await?;
            let n = c.read(&mut buf).await?;
            assert!(String::from_utf8_lossy(&buf[..n]).contains("+PONG"));

            // SET via text
            c.write_all(b"SET mykey myval\r\n").await?;
            let n = c.read(&mut buf).await?;
            assert!(String::from_utf8_lossy(&buf[..n]).contains("OK"));

            // GET via text; the response is a bulk string: $5\r\nmyval\r\n.
            c.write_all(b"GET mykey\r\n").await?;
            let n = c.read(&mut buf).await?;
            let got = String::from_utf8_lossy(&buf[..n]);
            assert!(got.contains("myval"), "got: {got:?}");

            // INCR via text
            c.write_all(b"SET counter 10\r\n").await?;

            let _n = c.read(&mut buf).await?;

            c.write_all(b"INCR counter\r\n").await?;

            let n = c.read(&mut buf).await?;
            let got = String::from_utf8_lossy(&buf[..n]);

            assert!(got.contains(":11"), "got: {got:?}");

            // QUIT
            c.write_all(b"QUIT\r\n").await?;
            let n = c.read(&mut buf).await?;
            assert!(String::from_utf8_lossy(&buf[..n]).contains("+OK"));

            Ok::<(), anyhow::Error>(())
        };

        tokio::try_join!(server, client)?;
        Ok(())
    }

    #[tokio::test(flavor = "current_thread")]
    #[allow(clippy::arc_with_non_send_sync)]
    async fn test_text_to_zsp_frame_conversion() {
        // Verify that `text_to_zsp_frame` parses lines correctly.
        let frame = ConnectionHandler::text_to_zsp_frame("SET foo bar").unwrap();
        if let ZspFrame::Array(items) = frame {
            assert_eq!(items.len(), 3);
            assert_eq!(items[0], ZspFrame::SimpleString(Cow::Owned("SET".into())));
            assert_eq!(items[1], ZspFrame::SimpleString(Cow::Owned("foo".into())));
            assert_eq!(items[2], ZspFrame::SimpleString(Cow::Owned("bar".into())));
        } else {
            panic!("Expected Array frame");
        }

        let frame = ConnectionHandler::text_to_zsp_frame("INCR counter").unwrap();
        if let ZspFrame::Array(items) = frame {
            assert_eq!(items.len(), 2);
        } else {
            panic!("Expected Array");
        }

        assert!(ConnectionHandler::text_to_zsp_frame("   ").is_none());
        assert!(ConnectionHandler::text_to_zsp_frame("").is_none());
    }
}
