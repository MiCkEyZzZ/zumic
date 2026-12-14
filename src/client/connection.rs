//! Asynchronous TCP client connection for the ZSP protocol.
//!
//! This module provides [`ClientConnection`], which manages an asynchronous
//! TCP connection to a ZSP server. It handles connection establishment,
//! command serialization, response decoding, and connection shutdown.
//!
//! The connection uses buffered Tokio I/O and configurable timeouts for
//! connecting, writing, and reading. Commands are encoded into ZSP frames
//! before transmission, and received frames are converted into client
//! responses.
//!
//! Internal conversion functions map supported commands and values to ZSP
//! frames and decode received frames into [`Response`] values.

use std::{net::SocketAddr, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, BufReader, BufWriter},
    net::TcpStream,
    time::timeout,
};
use tracing::{debug, trace};
use zumic_error::{ClientError, ResultExt, ZumicResult as ClientResult};

use crate::{
    zsp::{Command as ZspCommand, Response, ZspDecoder, ZspEncoder, ZspFrame},
    Sds, Value,
};

/// Manages an asynchronous TCP connection to a ZSP server.
pub struct ClientConnection {
    addr: SocketAddr,
    reader: BufReader<tokio::net::tcp::OwnedReadHalf>,
    writer: BufWriter<tokio::net::tcp::OwnedWriteHalf>,
    decoder: ZspDecoder<'static>,
    read_timeout: Duration,
    write_timeout: Duration,
}

impl ClientConnection {
    /// Establishes a TCP connection to a ZSP server.
    ///
    /// # Errors
    ///
    /// - The connection attempt exceeds `connect_timeout`.
    /// - The TCP connection cannot be established.
    pub async fn connect(
        addr: SocketAddr,
        connect_timeout: Duration,
        read_timeout: Duration,
        write_timeout: Duration,
    ) -> ClientResult<Self> {
        debug!("Connecting to {addr}");

        // Attempt to connect with a timeout
        let stream = timeout(connect_timeout, TcpStream::connect(addr))
            .await
            .map_err(|_| ClientError::ConnectionTimeout)?
            .map_err(|e| ClientError::ConnectionFailed {
                address: addr.to_string(),
                reason: e.to_string(),
            })?;
        debug!("Connection established with {addr}");

        // Split the stream into read/write halves
        let (read_half, write_half) = stream.into_split();
        let reader = BufReader::new(read_half);
        let writer = BufWriter::new(write_half);

        Ok(Self {
            addr,
            reader,
            writer,
            decoder: ZspDecoder::new(),
            read_timeout,
            write_timeout,
        })
    }

    /// Encodes and sends a command to the connected server.
    ///
    /// # Errors
    ///
    /// - The command cannot be converted into a supported ZSP frame.
    /// - Frame encoding fails.
    /// - The write or flush operation exceeds the configured timeout.
    /// - An I/O error occurs while writing to the connection.
    pub async fn send_command(
        &mut self,
        command: &ZspCommand,
    ) -> ClientResult<()> {
        trace!("Sending command: {command:?}");

        // Создаём фрейм из команды (нужно будет ф-я преобразования)
        let frame = command_to_frame(command)?;

        // Кодируем фрейм используя существующий ZspEncoder
        let encoded = ZspEncoder::encode(&frame).map_err(|e| ClientError::EncodingError {
            reason: e.to_string(),
        })?;

        // Отправляем с таймаутом
        timeout(self.write_timeout, self.writer.write_all(&encoded))
            .await
            .map_err(|_| ClientError::WriteTimeout)?
            .map_err(|e: std::io::Error| e)?;

        // Сбрасываем буфер
        timeout(self.write_timeout, self.writer.flush())
            .await
            .map_err(|_| ClientError::WriteTimeout)?
            .map_err(|e: std::io::Error| e)?;

        trace!("Command sent successfully");

        Ok(())
    }

    /// Reads and decodes the next response from the server.
    ///
    /// # Errors
    ///
    /// - The read operation exceeds the configured timeout.
    /// - The server closes the connection before a complete response is
    ///   received.
    /// - The incoming frame is malformed.
    /// - The receive buffer exceeds the 10 MiB limit.
    /// - The decoded frame cannot be converted into a supported response.
    pub async fn receive_response(&mut self) -> ClientResult<Response> {
        trace!("Waiting for server response");

        // Буфер для накопления байт между чтениями
        let mut read_buf: Vec<u8> = Vec::with_capacity(8192);

        loop {
            // Попытка декодировать уже имеющиеся байты
            if !read_buf.is_empty() {
                let boxed = read_buf.clone().into_boxed_slice();
                let total = boxed.len();
                let leaked: &'static mut [u8] = Box::leak(boxed);
                let mut slice: &'static [u8] = &leaked[..];
                match self.decoder.decode(&mut slice) {
                    Ok(Some(frame)) => {
                        let remaining = slice.len();
                        let consumed = total - remaining;
                        // удаляем потреблённые байты (кол-во consumed)
                        read_buf.drain(..consumed);
                        trace!("Frame received: {frame:?}");
                        let response = frame_to_response(frame)?;
                        trace!("Response parsed: {response:?}");
                        return Ok(response);
                    }
                    Ok(None) => {
                        // данные неполные — нужно читать ещё
                    }
                    Err(e) => {
                        return Err(ClientError::DecodingError {
                            reason: e.to_string(),
                        }
                        .into());
                    }
                }
            }

            // Читаем новые байты с таймаутом
            let mut tmp = vec![0u8; 4096];
            let n = timeout(self.read_timeout, self.reader.read(&mut tmp))
                .await
                .map_err(|_| ClientError::ReadTimeout)?
                .map_err(|e: std::io::Error| e)?;

            if n == 0 {
                return Err(ClientError::ConnectionClosed.into());
            }

            read_buf.extend_from_slice(&tmp[..n]);

            // Если буфер очень вырос — защитный предел
            if read_buf.len() > 10 * 1024 * 1024 {
                return Err(ClientError::Protocol {
                    reason: "Frame too large (>10MB)".to_string(),
                }
                .into());
            }

            // и loop продолжится — попытка декодирования выполнится снова
        }
    }

    /// Sends a command and waits for the corresponding server response.
    ///
    /// # Errors
    ///
    /// - Returns an error if sending the command or receiving its response
    ///   fails.
    pub async fn execute_command(
        &mut self,
        command: &ZspCommand,
    ) -> ClientResult<Response> {
        self.send_command(command)
            .await
            .context("Failed to send command")?;
        self.receive_response()
            .await
            .context("Failed to receive response")
    }

    /// Returns the socket address of the connected server.
    #[must_use]
    pub const fn server_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Shuts down the write half of the TCP connection.
    ///
    /// # Errors
    ///
    /// - Returns an error if shutting down the write half fails.
    pub async fn close(mut self) -> ClientResult<()> {
        debug!("Closing connection to {}", self.addr);
        self.writer
            .shutdown()
            .await
            .map_err(|e: std::io::Error| e)
            .context("Failed to shutdown connection")?;
        Ok(())
    }
}

#[allow(clippy::too_many_lines)]
/// Converts a client command into its corresponding ZSP protocol frame.
fn command_to_frame(command: &ZspCommand) -> ClientResult<ZspFrame<'static>> {
    use std::borrow::Cow;

    match command {
        ZspCommand::Ping { message } => {
            let mut frames = vec![ZspFrame::SimpleString(Cow::Borrowed("PING"))];
            if let Some(msg) = message {
                frames.push(ZspFrame::SimpleString(Cow::Owned(msg.clone())));
            }
            Ok(ZspFrame::Array(frames))
        }
        ZspCommand::Echo(msg) => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("ECHO")),
            ZspFrame::SimpleString(Cow::Owned(msg.clone())),
        ])),
        ZspCommand::Get { key } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("GET")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
        ])),
        ZspCommand::Set { key, value } => {
            let value_frame = value_to_frame(value)?;

            Ok(ZspFrame::Array(vec![
                ZspFrame::SimpleString(Cow::Borrowed("SET")),
                ZspFrame::SimpleString(Cow::Owned(key.clone())),
                value_frame,
            ]))
        }
        ZspCommand::Del { key } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("DEL")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
        ])),
        ZspCommand::Incr { key } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("INCR")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
        ])),
        ZspCommand::IncrBy { key, value } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("INCRBY")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
            ZspFrame::SimpleString(Cow::Owned(value.to_string())),
        ])),
        ZspCommand::Decr { key } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("DECR")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
        ])),
        ZspCommand::DecrBy { key, value } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("DECRBY")),
            ZspFrame::SimpleString(Cow::Owned(key.clone())),
            ZspFrame::SimpleString(Cow::Owned(value.to_string())),
        ])),
        ZspCommand::MSet { entries } => {
            let mut frames = vec![ZspFrame::SimpleString(Cow::Borrowed("MSET"))];

            for (key, value) in entries {
                frames.push(ZspFrame::SimpleString(Cow::Owned(key.clone())));
                frames.push(value_to_frame(value)?);
            }

            Ok(ZspFrame::Array(frames))
        }
        ZspCommand::MGet { keys } => {
            let mut frames = vec![ZspFrame::SimpleString(Cow::Borrowed("MGET"))];

            for key in keys {
                frames.push(ZspFrame::SimpleString(Cow::Owned(key.clone())));
            }

            Ok(ZspFrame::Array(frames))
        }
        ZspCommand::SetNx { key, value } => {
            let value_frame = value_to_frame(value)?;

            Ok(ZspFrame::Array(vec![
                ZspFrame::SimpleString(Cow::Borrowed("SETNX")),
                ZspFrame::SimpleString(Cow::Owned(key.clone())),
                value_frame,
            ]))
        }
        ZspCommand::Rename { from, to } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("RENAME")),
            ZspFrame::SimpleString(Cow::Owned(from.clone())),
            ZspFrame::SimpleString(Cow::Owned(to.clone())),
        ])),
        ZspCommand::RenameNx { from, to } => Ok(ZspFrame::Array(vec![
            ZspFrame::SimpleString(Cow::Borrowed("RENAMENX")),
            ZspFrame::SimpleString(Cow::Owned(from.clone())),
            ZspFrame::SimpleString(Cow::Owned(to.clone())),
        ])),
        ZspCommand::Info { section } => {
            let mut frames = vec![ZspFrame::SimpleString(Cow::Borrowed("INFO"))];
            if let Some(section) = section {
                frames.push(ZspFrame::SimpleString(Cow::Owned(section.clone())));
            }
            Ok(ZspFrame::Array(frames))
        }
        ZspCommand::SlowLog { subcommand, count } => {
            let mut frames = vec![
                ZspFrame::SimpleString(Cow::Borrowed("SLOWLOG")),
                ZspFrame::SimpleString(Cow::Owned(subcommand.clone())),
            ];

            if let Some(count) = count {
                let count = i64::try_from(*count).map_err(|_| ClientError::Protocol {
                    reason: "SLOWLOG count too large".to_string(),
                })?;
                frames.push(ZspFrame::Integer(count));
            }

            Ok(ZspFrame::Array(frames))
        }
        ZspCommand::Auth { user, pass } => {
            let mut frames = vec![ZspFrame::SimpleString(Cow::Borrowed("AUTH"))];

            if let Some(u) = user {
                frames.push(ZspFrame::SimpleString(Cow::Owned(u.clone())));
            }

            frames.push(ZspFrame::SimpleString(Cow::Owned(pass.clone())));

            Ok(ZspFrame::Array(frames))
        }
        _ => Err(ClientError::UnknownCommand {
            command: format!("{command:?}"),
        }
        .into()),
    }
}

/// Converts a storage value into its corresponding ZSP protocol frame.
fn value_to_frame(value: &Value) -> ClientResult<ZspFrame<'static>> {
    match value {
        Value::Str(s) => Ok(ZspFrame::BulkString(Some(s.to_vec()))),
        Value::Int(i) => Ok(ZspFrame::Integer(*i)),
        Value::Float(f) => Ok(ZspFrame::Float(*f)),
        Value::Bool(b) => Ok(ZspFrame::Bool(*b)),
        Value::Null => Ok(ZspFrame::Null),
        _ => Err(ClientError::Protocol {
            reason: format!("Unsupported value type: {value:?}"),
        }
        .into()),
    }
}

/// Converts a decoded ZSP frame into a client response.
#[allow(clippy::match_same_arms)]
fn frame_to_response(frame: ZspFrame) -> ClientResult<Response> {
    match frame {
        ZspFrame::SimpleString(s) => {
            if s == "OK" || s == "PONG" {
                Ok(Response::Ok)
            } else {
                Ok(Response::String(s.to_string()))
            }
        }
        ZspFrame::FrameError(err) => Ok(Response::Error(err)),
        ZspFrame::Integer(n) => Ok(Response::Integer(n)),
        ZspFrame::Float(f) => Ok(Response::Float(f)),
        ZspFrame::Bool(b) => Ok(Response::Bool(b)),
        ZspFrame::Null => Ok(Response::NotFound),
        ZspFrame::BulkString(Some(bytes)) => {
            let sds = Sds::from_vec(bytes);

            Ok(Response::Value(Value::Str(sds)))
        }
        ZspFrame::BulkString(None) => Ok(Response::NotFound),
        ZspFrame::Array(items) => {
            let mut values = Vec::with_capacity(items.len());
            for item in items {
                match frame_to_response(item)? {
                    Response::Value(v) => values.push(v),
                    Response::NotFound => values.push(Value::Null),
                    Response::Integer(n) => values.push(Value::Int(n)),
                    Response::Float(f) => values.push(Value::Float(f)),
                    Response::Bool(b) => values.push(Value::Bool(b)),
                    Response::String(s) => values.push(Value::Str(Sds::from_str(&s))),
                    Response::Ok => values.push(Value::Str(Sds::from_str("OK"))),
                    Response::Error(e) => values.push(Value::Str(Sds::from_str(&e))),
                    other => {
                        return Err(ClientError::Protocol {
                            reason: format!("Unsupported nested response: {other:?}"),
                        }
                        .into())
                    }
                }
            }
            Ok(Response::Value(Value::Array(values)))
        }
        _ => Err(ClientError::UnexpectedResponse.into()),
    }
}
