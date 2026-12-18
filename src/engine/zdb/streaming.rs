//! SAX-style streaming parser for ZDB dumps.
//!
//! Emits [`ParseEvent`]s while reading a dump, letting [`ParseHandler`]
//! implementations collect, count, filter, transform, or otherwise process
//! entries without loading the whole dump into memory.

use std::io::{self, BufReader, Read, Write};

use byteorder::{BigEndian, WriteBytesExt};
use zumic_error::{ensure, ResultExt, StackError, ZdbError, ZumicResult};

use super::{write_value, CompatibilityInfo, FormatVersion, VersionUtils, FILE_MAGIC, TAG_EOF};
use crate::{
    engine::{read_value_with_version, varint},
    Sds, Value,
};

/// Trait for handling parser events.
pub trait ParseHandler {
    /// Called for each parsing event.
    ///
    /// # Errors
    ///
    /// Returns an error to abort parsing or to signal that event handling
    /// failed.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()>;

    /// Whether the parser should continue after a recoverable error.
    fn should_continue_on_error(&self) -> bool {
        false
    }

    /// Called at the end of parsing to finalize the handler.
    ///
    /// # Errors
    ///
    /// Returns an error if finalization fails.
    fn finalize(&mut self) -> ZumicResult<()> {
        Ok(())
    }
}

/// Reader wrapper that computes a running CRC32 checksum.
pub struct Crc32Read<R: Read> {
    /// Inner reader.
    inner: R,

    /// Running CRC32 hasher.
    hasher: crc32fast::Hasher,

    /// Number of bytes read so far.
    bytes_read: u64,
}

/// Events emitted by the parser while processing a dump.
#[derive(Debug, Clone)]
pub enum ParseEvent {
    /// Start of a dump with version information.
    Header {
        /// Version of the dump.
        version: FormatVersion,

        /// Compatibility details for the dump.
        compatibility: CompatibilityInfo,
    },

    /// A key-value pair was found.
    Entry {
        /// Entry key.
        key: Sds,

        /// Entry value.
        value: Value,
    },

    /// End of the dump (successful completion).
    End,

    /// Parsing error (may be recoverable).
    Error {
        /// Error message.
        error: String,

        /// Key associated with the error, if any.
        key: Option<Sds>,

        /// Byte offset of the error, if known.
        offset: Option<u64>,

        /// Whether the error is recoverable.
        recoverable: bool,
    },
}

/// Statistics for a dump parse.
#[derive(Debug, Clone, Default)]
pub struct ParseStats {
    /// Number of bytes read.
    pub bytes_read: u64,

    /// Number of successfully processed records.
    pub records_parsed: u64,

    /// Number of parsing errors.
    pub errors_count: u64,

    /// Number of skipped records.
    pub skipped_records: u64,

    /// Version of the dump.
    pub version: Option<FormatVersion>,
}

/// SAX-style streaming parser for ZDB dumps.
pub struct StreamingParser<R: Read> {
    /// Buffered source reader.
    reader: BufReader<R>,

    /// Version detected from the dump header.
    version: Option<FormatVersion>,

    /// Parse statistics.
    stats: ParseStats,

    /// Version of the reader used for compatibility checks.
    reader_version: FormatVersion,
}

/// Handler that collects all records into a `Vec` (backward compatible).
#[derive(Debug, Default)]
pub struct CollectHandler {
    /// Collected key-value pairs.
    items: Vec<(Sds, Value)>,
}

/// Handler that gathers statistics without retaining values.
#[derive(Debug, Default)]
pub struct CountHandler {
    /// Total number of entries seen.
    total_entries: u64,

    /// Lengths of the keys seen.
    key_lengths: Vec<usize>,

    /// Version detected from the dump header.
    version: Option<FormatVersion>,
}

/// Handler that filters records by key.
pub struct FilterHandler<F>
where
    F: Fn(&Sds) -> bool,
{
    /// Predicate deciding which keys to keep.
    predicate: F,

    /// Matching key-value pairs.
    items: Vec<(Sds, Value)>,
}

/// Handler that invokes a callback for each record.
pub struct CallbackHandler<F>
where
    F: FnMut(Sds, Value) -> ZumicResult<()>,
{
    /// Callback invoked per entry.
    callback: F,
}

/// Handler that writes a transformed dump to another writer.
pub struct TransformHandler<W, F>
where
    W: Write,
    F: Fn(&Sds, &Value) -> Option<(Sds, Value)>,
{
    /// Destination writer.
    writer: W,

    /// Transformation applied to each entry.
    transform: F,

    /// Number of entries written.
    count: u64,
}

impl CollectHandler {
    /// Creates a new `CollectHandler`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the collected records.
    #[must_use]
    pub fn items(&self) -> &[(Sds, Value)] {
        &self.items
    }

    /// Consumes the handler and returns the collected records.
    #[must_use]
    pub fn into_items(self) -> Vec<(Sds, Value)> {
        self.items
    }
}

impl CountHandler {
    /// Creates a new `CountHandler`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the total number of records.
    #[must_use]
    pub const fn total_entries(&self) -> u64 {
        self.total_entries
    }

    /// Returns the average key length.
    #[must_use]
    pub fn avg_key_length(&self) -> f64 {
        if self.key_lengths.is_empty() {
            0.0
        } else {
            self.key_lengths.iter().sum::<usize>() as f64 / self.key_lengths.len() as f64
        }
    }

    /// Returns the dump version.
    #[must_use]
    pub const fn version(&self) -> Option<FormatVersion> {
        self.version
    }
}

impl<R: Read> StreamingParser<R> {
    /// Creates a new parser from a reader using the current format version.
    #[must_use]
    pub fn new(reader: R) -> Self {
        Self::new_with_version(reader, FormatVersion::current())
    }

    /// Creates a parser with an explicitly specified reader version.
    #[must_use]
    pub fn new_with_version(
        reader: R,
        reader_version: FormatVersion,
    ) -> Self {
        Self {
            reader: BufReader::with_capacity(64 * 1024, reader),
            version: None,
            stats: ParseStats::default(),
            reader_version,
        }
    }

    /// Parses the dump, invoking the handler for each event.
    ///
    /// # Errors
    ///
    /// Returns an error if the header is invalid, the reader and dump versions
    /// are incompatible, the handler rejects an event, or the dump is corrupt.
    pub fn parse<H: ParseHandler>(
        &mut self,
        handler: &mut H,
    ) -> ZumicResult<()> {
        // Read and validate the header.
        let version = self.read_and_validate_header()?;
        self.version = Some(version);
        self.stats.version = Some(version);

        // Check compatibility.
        let compatibility = VersionUtils::validate_compatibility(self.reader_version, version)
            .map_err(ZdbError::from)?;

        // Emit the Header event.
        handler.handle_event(ParseEvent::Header {
            version,
            compatibility: compatibility.clone(),
        })?;

        // Read records until EOF.
        loop {
            let offset = self.stats.bytes_read;

            match self.read_next_entry(version, offset) {
                Ok(Some((key, value))) => {
                    self.stats.records_parsed += 1;

                    // Emit the Entry event.
                    if let Err(e) = handler.handle_event(ParseEvent::Entry {
                        key: key.clone(),
                        value,
                    }) {
                        // The handler returned an error.
                        let error_event = ParseEvent::Error {
                            error: e.to_string(),
                            key: Some(key),
                            offset: Some(offset),
                            recoverable: false,
                        };

                        handler.handle_event(error_event)?;
                        return Err(e);
                    }
                }
                Ok(None) => {
                    // Reached EOF.
                    break;
                }
                Err(e) => {
                    self.stats.errors_count += 1;

                    // Check whether the error is recoverable.
                    let recoverable = e
                        .downcast_ref::<ZdbError>()
                        .is_some_and(ZdbError::is_recoverable);

                    // Build the error event.
                    let error_event = ParseEvent::Error {
                        error: e.to_string(),
                        key: None,
                        offset: Some(offset),
                        recoverable,
                    };

                    handler.handle_event(error_event.clone())?;

                    // Decide whether to continue.
                    if !handler.should_continue_on_error() {
                        return Err(e);
                    }
                    self.stats.skipped_records += 1;
                }
            }
        }

        // Emit the End event.
        handler.handle_event(ParseEvent::End)?;

        // Finalize the handler.
        handler.finalize()?;

        Ok(())
    }

    /// Returns the parse statistics.
    pub const fn stats(&self) -> &ParseStats {
        &self.stats
    }

    /// Returns the dump version, if the header has been read.
    pub const fn version(&self) -> Option<FormatVersion> {
        self.version
    }

    /// Consumes the parser and returns the inner `BufReader<R>`.
    pub fn into_inner(self) -> BufReader<R> {
        self.reader
    }

    /// Reads and validates the dump header, returning its version.
    ///
    /// # Errors
    ///
    /// Returns an error if the magic number or version byte is invalid or the
    /// input ends prematurely.
    fn read_and_validate_header(&mut self) -> ZumicResult<FormatVersion> {
        let start_offset = self.stats.bytes_read;

        // Read the magic number.
        let mut magic = [0u8; 3];
        self.reader
            .read_exact(&mut magic)
            .map_err(|_| ZdbError::UnexpectedEof {
                context: "reading magic number".to_string(),
                offset: Some(start_offset),
                key: None,
                expected_bytes: Some(3),
                got_bytes: Some(0),
            })?;
        self.stats.bytes_read += 3;

        ensure!(
            &magic == FILE_MAGIC,
            ZdbError::InvalidMagic {
                expected: *FILE_MAGIC,
                got: magic
            }
        );

        // Read the version.
        let mut version_bytes = [0u8; 1];
        self.reader
            .read_exact(&mut version_bytes)
            .map_err(|_| ZdbError::UnexpectedEof {
                context: "reading version byte".to_string(),
                offset: Some(start_offset),
                key: None,
                expected_bytes: Some(1),
                got_bytes: Some(0),
            })?;
        self.stats.bytes_read += 1;

        let version = FormatVersion::try_from(version_bytes[0]).map_err(ZdbError::from)?;

        Ok(version)
    }

    /// Reads the next entry, or `None` at `TAG_EOF`.
    ///
    /// # Errors
    ///
    /// Returns an error if the key length is malformed or too large, the input
    /// ends prematurely, or the value cannot be decoded.
    #[allow(clippy::too_many_lines)]
    fn read_next_entry(
        &mut self,
        version: FormatVersion,
        offset: u64,
    ) -> ZumicResult<Option<(Sds, Value)>> {
        const MAX_KEY_SIZE: usize = 512 * 1024 * 1024; // 512 MB.

        // Try to read the first byte.
        let mut peek = [0u8; 1];

        match self.reader.read_exact(&mut peek) {
            Ok(()) => {
                // Successfully read a byte; account for it.
                self.stats.bytes_read += 1;
            }
            Err(ref e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                // If no records have been parsed yet, treat this as a valid
                // EOF.
                if self.stats.records_parsed == 0 {
                    return Ok(None);
                }

                return Err(ZdbError::UnexpectedEof {
                    context: "expecting next entry".to_string(),
                    offset: Some(offset),
                    key: None,
                    expected_bytes: Some(1),
                    got_bytes: Some(0),
                }
                .into());
            }
            Err(e) => return Err(StackError::from(e)),
        }

        // Check for `TAG_EOF`.
        if peek[0] == TAG_EOF {
            return Ok(None);
        }

        // Number of bytes occupied by the length field (including the already
        // read `peek[0]`).
        let mut length_field_bytes: usize;

        // Read the key length: for V3 a varint (the first byte is already in
        // `peek[0]`), for V1/V2 a 4-byte big-endian integer (the first byte is
        // already in `peek[0]`).
        let key_len = if version.uses_varint() {
            // V3: varint handling, with the first byte in `peek[0]`.
            length_field_bytes = 1; // Already-read byte.

            let mut value = u32::from(peek[0] & 0x7F);

            if (peek[0] & 0x80) == 0 {
                // Single-byte varint.
                value as usize
            } else {
                let mut shift = 7;
                let mut consumed = 1usize; // Already-read byte.

                loop {
                    let mut b = [0u8; 1];

                    self.reader
                        .read_exact(&mut b)
                        .map_err(|_| ZdbError::UnexpectedEof {
                            context: "reading varint key length continuation".to_string(),
                            offset: Some(offset),
                            key: None,
                            expected_bytes: Some(1),
                            got_bytes: Some(0),
                        })?;
                    // Account for the read continuation byte.
                    self.stats.bytes_read += 1;

                    consumed += 1;
                    length_field_bytes += 1;

                    let byte = b[0];

                    value |= u32::from(byte & 0x7F) << shift;

                    if (byte & 0x80) == 0 {
                        break;
                    }

                    shift += 7;

                    // Guard: a varint for a `u32` must not exceed
                    // `MAX_VARINT_LEN` bytes.
                    if consumed >= varint::MAX_VARINT_LEN {
                        return Err(ZdbError::ParseError {
                            structure: "varint".to_string(),
                            reason: format!(
                                "Varint too long (>{} bytes), possible corruption",
                                varint::MAX_VARINT_LEN
                            ),
                            offset: Some(offset),
                            key: None,
                        }
                        .into());
                    }
                }

                value as usize
            }
        } else {
            // V1/V2: fixed 4-byte big-endian length.
            let mut len_buf = [0u8; 4];

            len_buf[0] = peek[0];

            self.reader
                .read_exact(&mut len_buf[1..])
                .map_err(|_| ZdbError::UnexpectedEof {
                    context: "reading key length".to_string(),
                    offset: Some(offset),
                    key: None,
                    expected_bytes: Some(4),
                    got_bytes: Some(1),
                })?;

            // Account for the additional 3 bytes.
            self.stats.bytes_read += 3;

            length_field_bytes = 4;

            u32::from_be_bytes(len_buf) as usize
        };

        ensure!(
            key_len <= MAX_KEY_SIZE,
            ZdbError::SizeLimit {
                what: "key".to_string(),
                size: key_len as u64,
                limit: MAX_KEY_SIZE as u64,
                offset: Some(offset),
                key: None
            }
        );

        // Read the key.
        let mut key_bytes = vec![0u8; key_len];

        self.reader
            .read_exact(&mut key_bytes)
            .map_err(|_| ZdbError::UnexpectedEof {
                context: "reading key bytes".to_string(),
                offset: Some(offset + length_field_bytes as u64),
                key: None,
                expected_bytes: Some(key_len as u64),
                got_bytes: Some(0),
            })?;

        self.stats.bytes_read += key_len as u64;

        let key = Sds::from_vec(key_bytes);
        let key_str = String::from_utf8_lossy(key.as_bytes()).to_string();
        // Compute the value offset: base offset + length field + key length.
        let value_offset = offset + length_field_bytes as u64 + key_len as u64;
        let value =
            read_value_with_version(&mut self.reader, version, Some(&key_str), value_offset)?;

        Ok(Some((key, value)))
    }
}

impl<R: Read> Crc32Read<R> {
    /// Creates a new `Crc32Read`.
    pub fn new(inner: R) -> Self {
        Self {
            inner,
            hasher: crc32fast::Hasher::new(),
            bytes_read: 0,
        }
    }

    /// Consumes the wrapper and returns `(inner, crc)`.
    pub fn into_inner_and_finalize(self) -> (R, u32) {
        let crc = self.hasher.finalize();

        (self.inner, crc)
    }

    /// Returns the number of bytes read so far.
    pub const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }

    /// Returns the current (not yet finalized) CRC.
    pub fn current_crc(&self) -> u32 {
        self.hasher.clone().finalize()
    }
}

impl ParseHandler for CollectHandler {
    /// Pushes each `Entry` event into the internal collection.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()> {
        if let ParseEvent::Entry { key, value } = event {
            self.items.push((key, value));
        }

        Ok(())
    }
}

impl<F> FilterHandler<F>
where
    F: Fn(&Sds) -> bool,
{
    /// Creates a handler with the given filtering predicate.
    pub const fn new(predicate: F) -> Self {
        Self {
            predicate,
            items: Vec::new(),
        }
    }

    /// Returns the filtered records.
    pub fn items(&self) -> &[(Sds, Value)] {
        &self.items
    }

    /// Consumes the handler and returns the filtered records.
    pub fn into_items(self) -> Vec<(Sds, Value)> {
        self.items
    }
}

impl<F> ParseHandler for FilterHandler<F>
where
    F: Fn(&Sds) -> bool,
{
    /// Keeps `Entry` events whose key matches the predicate.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()> {
        if let ParseEvent::Entry { key, value } = event {
            if (self.predicate)(&key) {
                self.items.push((key, value));
            }
        }

        Ok(())
    }
}

impl ParseHandler for CountHandler {
    /// Records the header version and accumulates entry/key statistics.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()> {
        match event {
            ParseEvent::Header { version, .. } => {
                self.version = Some(version);
            }
            ParseEvent::Entry { key, .. } => {
                self.total_entries += 1;
                self.key_lengths.push(key.len());
            }
            _ => {}
        }

        Ok(())
    }
}

impl<F> CallbackHandler<F>
where
    F: FnMut(Sds, Value) -> ZumicResult<()>,
{
    /// Creates a handler with the given per-entry callback.
    pub const fn new(callback: F) -> Self {
        Self { callback }
    }
}

impl<F> ParseHandler for CallbackHandler<F>
where
    F: FnMut(Sds, Value) -> ZumicResult<()>,
{
    /// Invokes the callback for each `Entry` event.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()> {
        if let ParseEvent::Entry { key, value } = event {
            (self.callback)(key, value)?;
        }

        Ok(())
    }
}

impl<W, F> TransformHandler<W, F>
where
    W: Write,
    F: Fn(&Sds, &Value) -> Option<(Sds, Value)>,
{
    /// Creates a handler that transforms entries and writes them out.
    pub const fn new(
        writer: W,
        transform: F,
    ) -> Self {
        Self {
            writer,
            transform,
            count: 0,
        }
    }

    /// Returns the number of records written.
    pub const fn count(&self) -> u64 {
        self.count
    }
}

impl<W, F> ParseHandler for TransformHandler<W, F>
where
    W: Write,
    F: Fn(&Sds, &Value) -> Option<(Sds, Value)>,
{
    /// Writes the header, transformed entries, and the EOF marker.
    fn handle_event(
        &mut self,
        event: ParseEvent,
    ) -> ZumicResult<()> {
        match event {
            ParseEvent::Header { version, .. } => {
                // Write the header.
                self.writer
                    .write_all(FILE_MAGIC)
                    .context("Failed to write magic")?;
                self.writer
                    .write_all(&[version as u8])
                    .context("Failed to write version")?;
            }
            ParseEvent::Entry { key, value } => {
                // Apply the transformation.
                if let Some((new_key, new_value)) = (self.transform)(&key, &value) {
                    let kb = new_key.as_bytes();

                    self.writer
                        .write_u32::<BigEndian>(kb.len() as u32)
                        .context("Failed to write key length")?;
                    self.writer.write_all(kb).context("Failed to write key")?;

                    write_value(&mut self.writer, &new_value).context("Failed to write value")?;

                    self.count += 1;
                }
            }
            ParseEvent::End => {
                // Write EOF.
                self.writer.write_all(&[TAG_EOF])?;
            }
            ParseEvent::Error { .. } => {}
        }

        Ok(())
    }
}

impl<R: Read> Read for Crc32Read<R> {
    /// Reads from the inner reader and updates the running CRC32.
    fn read(
        &mut self,
        buf: &mut [u8],
    ) -> io::Result<usize> {
        let n = self.inner.read(buf)?;

        if n > 0 {
            self.hasher.update(&buf[..n]);
            self.bytes_read += n as u64;
        }

        Ok(n)
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::engine::write_stream;

    #[test]
    fn test_collect_handler() {
        let items = vec![
            (Sds::from_str("key1"), Value::Int(1)),
            (Sds::from_str("key2"), Value::Str(Sds::from_str("value2"))),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.clone().into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = CollectHandler::new();

        parser.parse(&mut handler).unwrap();

        assert_eq!(handler.items(), &items);
    }

    #[test]
    fn test_filter_handler() {
        let items = vec![
            (Sds::from_str("user:1"), Value::Int(1)),
            (Sds::from_str("post:1"), Value::Int(2)),
            (Sds::from_str("user:2"), Value::Int(3)),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = FilterHandler::new(|key| key.starts_with(b"user:"));

        parser.parse(&mut handler).unwrap();

        assert_eq!(handler.items().len(), 2);
        assert!(handler.items()[0].0.starts_with(b"user:"));
        assert!(handler.items()[1].0.starts_with(b"user:"));
    }

    #[test]
    fn test_count_handler() {
        let items = vec![
            (Sds::from_str("a"), Value::Int(1)),
            (Sds::from_str("bb"), Value::Int(2)),
            (Sds::from_str("ccc"), Value::Int(3)),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = CountHandler::new();

        parser.parse(&mut handler).unwrap();

        assert_eq!(handler.total_entries(), 3);

        let avg = handler.avg_key_length();

        assert!((avg - 2.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_callback_handler() {
        let items = vec![(Sds::from_str("key"), Value::Int(42))];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut collected = Vec::new();
        let mut handler = CallbackHandler::new(|key, value| {
            collected.push((key, value));
            Ok(())
        });

        parser.parse(&mut handler).unwrap();

        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].0, Sds::from_str("key"));
    }

    #[test]
    fn test_parse_stats() {
        let items = vec![
            (Sds::from_str("key1"), Value::Int(1)),
            (Sds::from_str("key2"), Value::Int(2)),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = CollectHandler::new();

        parser.parse(&mut handler).unwrap();

        let stats = parser.stats();

        assert_eq!(stats.records_parsed, 2);
        assert_eq!(stats.errors_count, 0);
        assert!(stats.bytes_read > 0);
    }

    #[test]
    fn test_parser_stats() {
        let items = vec![
            (Sds::from_str("key1"), Value::Int(1)),
            (Sds::from_str("key2"), Value::Int(2)),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = CollectHandler::new();

        parser.parse(&mut handler).unwrap();

        let stats = parser.stats();

        assert_eq!(stats.records_parsed, 2);
        assert_eq!(stats.errors_count, 0);
        assert!(stats.bytes_read > 0);
    }

    #[test]
    fn test_empty_dump() {
        let mut buf = Vec::new();

        write_stream(&mut buf, Vec::<(Sds, Value)>::new().into_iter()).unwrap();

        let mut parser = StreamingParser::new(Cursor::new(buf));
        let mut handler = CollectHandler::new();

        parser.parse(&mut handler).unwrap();

        assert_eq!(handler.items().len(), 0);
    }
}
