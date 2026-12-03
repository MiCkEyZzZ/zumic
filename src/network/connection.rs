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
    network::{
        connection_registry::ConnectionRegistry,
        connection_state::{ConnectionInfo, ConnectionState},
    },
    zsp::{ZspDecoder, ZspEncoder, ZspFrame},
    Sds, StorageEngine, Value,
};

/// Конфигурация для обработки соединений.
#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// Максимальное кол-во одновременных соединений
    pub max_connections: usize,

    /// Максимальное кол-во соединений с одного IP
    pub max_connections_per_ip: usize,

    /// Таймаут простоя соединения (idle timeout)
    pub idle_timeout: Duration,

    /// Таймаут чтения команды
    pub read_timeout: Duration,

    /// Таймаут записи ответа
    pub write_timeout: Duration,

    /// Размер буфера для чтения
    pub read_buffer_size: usize,
}

/// Менеджер соединений.
#[derive(Debug)]
pub struct ConnectionManager {
    config: ConnectionConfig,
    connection_semaphore: Arc<Semaphore>,
    ip_connections: Arc<RwLock<HashMap<std::net::IpAddr, AtomicU32>>>,
    active_connections: Arc<AtomicUsize>,
    shutdown_signal: Arc<tokio::sync::Notify>,
    registry: Arc<ConnectionRegistry>,
}

/// Обработчик отдельного соединения.
pub struct ConnectionHandler {
    connection_id: u32,
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: OwnedWriteHalf,
    addr: SocketAddr,
    engine: Arc<StorageEngine>,
    config: ConnectionConfig,
    shutdown_signal: Arc<tokio::sync::Notify>,
    last_activity: Instant,
    decoder: ZspDecoder<'static>,
    recv_buf: Vec<u8>,
    connection_info: Arc<ConnectionInfo>,
}

/// Контекст обработки соединения.
struct ProcessContext<'a> {
    engine: &'a Arc<StorageEngine>,
    config: &'a ConnectionConfig,
    connection_info: &'a Arc<ConnectionInfo>,
    connection_id: u32,
    addr: SocketAddr,
}

impl ConnectionManager {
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

    #[must_use]
    pub fn active_connections(&self) -> usize {
        self.active_connections.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn registry(&self) -> &Arc<ConnectionRegistry> {
        &self.registry
    }

    #[must_use]
    pub fn shutdown(&self) {
        info!("Initiating graceful shutdown for connection manager");

        self.shutdown_signal.notify_waiters();
    }

    /// # Errors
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

    /// # Errors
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
            Ok(_) => debug!(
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
        }
    }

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
                _ = shutdown.notified() => {
                    info!("Connection {} ({}): Received shutdown signal", connection_id, addr);
                    ctx.connection_info.set_state(ConnectionState::Closing);
                    Self::send_response(&mut self.writer, "-ERR Server shutting down\r\n", ctx.config.write_timeout).await?;
                    break;
                }

                _ = sleep(ctx.config.idle_timeout) => {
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
                                &ctx,
                                n as u64,
                            ).await {
                                error!("Connection {} ({}): Processing error: {}", connection_id, addr, e);
                                ctx.connection_info.record_error();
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

    /// Главный диспетчер буфера — определяет протокол и направляет
    /// в единый ZSP-пайплайн.
    async fn process_buffer(
        recv_buf: &mut Vec<u8>,
        decoder: &mut ZspDecoder<'static>,
        writer: &mut OwnedWriteHalf,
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
            // ── ZSP-протокол (CLI) ──────────────────────────────────────────
            Self::process_zsp_frame(recv_buf, decoder, writer, ctx, bytes_received).await
        } else {
            // ── Текстовый протокол (nc/telnet) ──────────────────────────────
            // Конвертируем текст в ZspFrame и пускаем через тот же пайплайн.
            Self::process_text_line(recv_buf, writer, ctx, bytes_received).await
        }
    }

    /// Читает одну текстовую строку, конвертирует её в `ZspFrame`
    /// и передаёт в `handle_zsp_frame` — тот же обработчик, что и для CLI.
    async fn process_text_line(
        recv_buf: &mut Vec<u8>,
        writer: &mut OwnedWriteHalf,
        ctx: &ProcessContext<'_>,
        bytes_received: u64,
    ) -> Result<()> {
        let Some(pos) = recv_buf.iter().position(|&b| b == b'\n') else {
            // Строка ещё не пришла полностью — ждём.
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

        // Специальные случаи, которые не идут через parse_command:
        // PING и QUIT обрабатываем прямо здесь.
        match trimmed.to_uppercase().as_str() {
            "PING" => {
                Self::send_response(writer, "+PONG\r\n", ctx.config.write_timeout).await?;
                ctx.connection_info.record_command(bytes_received, 7);
                ctx.connection_info.set_state(ConnectionState::Idle);
                return Ok(());
            }
            s if s.starts_with("PING ") => {
                let msg = &trimmed[5..];
                let resp = format!("+{msg}\r\n");
                let len = resp.len() as u64;
                Self::send_response(writer, &resp, ctx.config.write_timeout).await?;
                ctx.connection_info.record_command(bytes_received, len);
                ctx.connection_info.set_state(ConnectionState::Idle);
                return Ok(());
            }
            "QUIT" => {
                Self::send_response(writer, "+OK\r\n", ctx.config.write_timeout).await?;
                ctx.connection_info.set_state(ConnectionState::Closing);
                return Err(anyhow!("Client quit"));
            }
            "" => {
                ctx.connection_info.set_state(ConnectionState::Idle);
                return Ok(());
            }
            _ => {}
        }

        // Все остальные команды — конвертируем в ZspFrame и пускаем
        // через тот же единый пайплайн.
        match Self::text_to_zsp_frame(trimmed) {
            Some(frame) => {
                if let Err(e) = Self::handle_zsp_frame(
                    ctx.engine,
                    frame,
                    writer,
                    ctx.config,
                    ctx.connection_info,
                )
                .await
                {
                    error!(
                        "Connection {} ({}): text command error: {}",
                        ctx.connection_id, ctx.addr, e
                    );
                    ctx.connection_info.record_error();
                }
                ctx.connection_info.record_command(bytes_received, 0);
            }
            None => {
                Self::send_response(writer, "-ERR Unknown command\r\n", ctx.config.write_timeout)
                    .await?;
                ctx.connection_info.record_error();
            }
        }

        ctx.connection_info.set_state(ConnectionState::Idle);
        Ok(())
    }

    /// Конвертирует текстовую строку вида `SET key value`
    /// в `ZspFrame::Array([InlineString("SET"), InlineString("key"), ...])`.
    ///
    /// Возвращает `None` только если строка пустая после trim.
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

    async fn process_zsp_frame(
        recv_buf: &mut Vec<u8>,
        decoder: &mut ZspDecoder<'static>,
        writer: &mut OwnedWriteHalf,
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
                )
                .await
                {
                    error!(
                        "Connection {} ({}): ZSP handling error: {}",
                        ctx.connection_id, ctx.addr, e
                    );
                    ctx.connection_info.record_error();
                }

                ctx.connection_info.record_command(bytes_received, 0);
                ctx.connection_info.set_state(ConnectionState::Idle);
            }
            Ok(None) => {
                // Неполный фрейм — ждём ещё данных.
            }
            Err(e) => {
                error!(
                    "Connection {} ({}): ZSP decode error: {}",
                    ctx.connection_id, ctx.addr, e
                );
                ctx.connection_info.record_error();
                let err_frame = ZspFrame::FrameError(format!("ERR zsp decode: {e}"));
                let enc = ZspEncoder::encode(&err_frame)
                    .map_err(|e| anyhow::anyhow!("Zsp encode failed: {e}"))?;
                timeout(ctx.config.write_timeout, writer.write_all(&enc))
                    .await
                    .context("Write timeout")??;
            }
        }

        Ok(())
    }

    /// Единая точка выполнения команды для обоих протоколов.
    /// Вызывается как из текстового, так и из ZSP пути.
    async fn handle_zsp_frame(
        engine: &Arc<StorageEngine>,
        frame: ZspFrame<'static>,
        writer: &mut OwnedWriteHalf,
        config: &ConnectionConfig,
        connection_info: &Arc<ConnectionInfo>,
    ) -> Result<()> {
        use crate::network::zsp::protocol::parser::parse_command;

        match parse_command(frame) {
            Ok(store_cmd) => match execute_store_command(engine, store_cmd) {
                Ok(resp_frame) => {
                    let encoded = ZspEncoder::encode(&resp_frame)
                        .map_err(|e| anyhow::anyhow!("Encode error: {e}"))?;
                    let bytes_sent = encoded.len() as u64;

                    timeout(config.write_timeout, writer.write_all(&encoded))
                        .await
                        .context("Write timeout")??;
                    timeout(config.write_timeout, writer.flush())
                        .await
                        .context("Write timeout")??;

                    connection_info.record_command(0, bytes_sent);
                }
                Err(e) => {
                    connection_info.record_error();
                    let err_frame = ZspFrame::FrameError(format!("ERR exec: {e}"));
                    let enc = ZspEncoder::encode(&err_frame)
                        .map_err(|e| anyhow::anyhow!("Encode error: {e}"))?;
                    timeout(config.write_timeout, writer.write_all(&enc))
                        .await
                        .context("Write timeout")??;
                }
            },
            Err(e) => {
                connection_info.record_error();
                let err_frame = ZspFrame::FrameError(format!("ERR parse: {e}"));
                let enc = ZspEncoder::encode(&err_frame)
                    .map_err(|e| anyhow::anyhow!("Encode error: {e}"))?;
                timeout(config.write_timeout, writer.write_all(&enc))
                    .await
                    .context("Write timeout")??;
            }
        }

        Ok(())
    }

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

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            max_connections: 10000,
            max_connections_per_ip: 100,
            idle_timeout: Duration::from_secs(300),
            read_timeout: Duration::from_secs(30),
            write_timeout: Duration::from_secs(10),
            read_buffer_size: 8192,
        }
    }
}

fn execute_store_command(
    engine: &Arc<StorageEngine>,
    cmd: crate::StoreCommand,
) -> Result<ZspFrame<'static>, String> {
    match cmd {
        crate::StoreCommand::Set(c) => engine
            .set(&Sds::from(c.key.as_bytes()), c.value)
            .map(|_| ZspFrame::SimpleString(Cow::Owned("OK".into())))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Get(c) => {
            match engine
                .get(&Sds::from(c.key.as_bytes()))
                .map_err(|e| e.to_string())?
            {
                Some(Value::Str(s)) => Ok(ZspFrame::BulkString(Some(s.to_vec()))),
                Some(Value::Int(i)) => Ok(ZspFrame::Integer(i)),
                Some(Value::Float(f)) => Ok(ZspFrame::Float(f)),
                Some(Value::Bool(b)) => Ok(ZspFrame::Bool(b)),
                Some(_) => Err("ERR unsupported value type for GET".into()),
                None => Ok(ZspFrame::BulkString(None)),
            }
        }

        crate::StoreCommand::Del(c) => engine
            .del(&Sds::from(c.key.as_bytes()))
            .map(|deleted| ZspFrame::Integer(if deleted { 1 } else { 0 }))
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
            .map(|_| ZspFrame::SimpleString(Cow::Owned("OK".into())))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Renamenx(c) => engine
            .renamenx(&Sds::from(c.from.as_bytes()), &Sds::from(c.to.as_bytes()))
            .map(|ok| ZspFrame::Integer(if ok { 1 } else { 0 }))
            .map_err(|e| e.to_string()),

        crate::StoreCommand::Auth(_) => {
            // TODO: implement auth
            Ok(ZspFrame::SimpleString(Cow::Owned("OK".into())))
        }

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
                idle_timeout: Duration::from_secs(60),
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

            // GET via text — ответ приходит как BinaryString: $5\r\nmyval\r\n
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
        // Проверяем что text_to_zsp_frame правильно разбирает строки.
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
