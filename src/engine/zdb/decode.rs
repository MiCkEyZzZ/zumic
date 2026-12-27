//! ZDB dump and value decoding.
//!
//! Provides [`StreamReader`] for streaming dumps and version-aware `read_*`
//! helpers that decode tagged values with size limits, CRC validation, and
//! optional compression.

use std::{
    collections::HashSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
};

use byteorder::{BigEndian, ReadBytesExt};
use crc32fast::Hasher;
use ordered_float::OrderedFloat;
use zumic_error::{ensure, ResultExt, ZdbError, ZdbVersionError, ZumicResult};

use super::{
    streaming::{CollectHandler, StreamingParser},
    CompatibilityInfo, Crc32Read, FormatVersion, VersionUtils, FILE_MAGIC, TAG_ARRAY, TAG_BITMAP,
    TAG_BOOL, TAG_COMPRESSED, TAG_EOF, TAG_FLOAT, TAG_HASH, TAG_HLL, TAG_INT, TAG_NULL, TAG_SET,
    TAG_STR, TAG_ZSET,
};
use crate::{
    database::{Bitmap, HllDense, HllEncoding, MurmurHasher, SERIALIZATION_VERSION},
    engine::varint,
    Dict, Hll, Sds, SkipList, SmartHash, Value,
};

/// Size of the dense [`HyperLogLog`] register array in bytes.
const DENSE_SIZE: usize = 16 * 1024;

/// Maximum compressed block size in bytes (100 MB).
const MAX_COMPRESSED_SIZE: u32 = 100 * 1024 * 1024;

/// Maximum string or key size in bytes (512 MB).
const MAX_STRING_SIZE: u32 = 512 * 1024 * 1024;

/// Maximum number of elements in a single collection (10M).
const MAX_COLLECTION_SIZE: u32 = 10_000_000;

/// Maximum bitmap size in bytes (100 MB).
const MAX_BITMAP_SIZE: u32 = 100 * 1024 * 1024;

/// An iterator over `(key, value)` pairs from a streaming dump.
///
/// Reads one entry at a time from `r` until it encounters `TAG_EOF`.
pub struct StreamReader<R: Read> {
    /// Underlying byte source.
    inner: R,

    /// Version of the dump being read.
    version: FormatVersion,

    /// Whether the `TAG_EOF` marker has already been reached.
    done: bool,

    /// Version compatibility details for the dump.
    compatibility_info: CompatibilityInfo,

    /// Number of bytes consumed so far.
    bytes_read: u64,
}

impl<R: Read> StreamReader<R> {
    /// Creates a new stream reader and validates version compatibility.
    ///
    /// # Errors
    ///
    /// Returns an error if the magic number is invalid, the version byte is
    /// unsupported, or the dump version is incompatible with the reader.
    pub fn new(r: R) -> ZumicResult<Self> {
        Self::new_with_version(r, FormatVersion::current())
    }

    /// Creates a stream reader with an explicitly specified reader version.
    ///
    /// # Errors
    ///
    /// Returns an error if the magic number is invalid, the version byte is
    /// unsupported, or the dump version is incompatible with `reader_version`.
    pub fn new_with_version(
        mut r: R,
        reader_version: FormatVersion,
    ) -> ZumicResult<Self> {
        let start_pos = 0u64;
        let mut magic = [0; 3];

        r.read_exact(&mut magic)
            .context("Failed to read magic number")?;

        ensure!(
            &magic == FILE_MAGIC,
            ZdbError::InvalidMagic {
                expected: *FILE_MAGIC,
                got: magic
            }
        );

        // Read the dump version.
        let version_byte = r.read_u8().context("Failed to read version byte")?;
        let dump_version = FormatVersion::try_from(version_byte).map_err(|_| {
            ZdbError::Version(ZdbVersionError::UnsupportedVersion {
                found: version_byte,
                supported: vec![0, 1, 2, 3],
                offset: Some(start_pos + 3),
                key: None,
            })
        })?;

        // Check compatibility.
        let compatibility_info = VersionUtils::validate_compatibility(reader_version, dump_version)
            .map_err(ZdbError::from)?;

        Ok(Self {
            inner: r,
            version: dump_version,
            done: false,
            compatibility_info,
            bytes_read: 4,
        })
    }

    /// Returns the version of the dump.
    pub const fn version(&self) -> FormatVersion {
        self.version
    }

    /// Returns the version compatibility information.
    pub const fn compatibility_info(&self) -> &CompatibilityInfo {
        &self.compatibility_info
    }

    /// Returns the compatibility warnings.
    pub fn warnings(&self) -> &[String] {
        &self.compatibility_info.warnings
    }

    /// Returns the number of bytes consumed so far.
    pub const fn bytes_read(&self) -> u64 {
        self.bytes_read
    }
}

impl<R: Read> Iterator for StreamReader<R> {
    type Item = ZumicResult<(Sds, Value)>;

    /// Reads and returns the next entry, or `None` once `TAG_EOF` is reached.
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }

        let offset = self.bytes_read;

        // Check for EOF.
        let mut peek = [0u8; 1];
        match self.inner.read_exact(&mut peek) {
            Ok(()) => self.bytes_read += 1,
            Err(_) => {
                return Some(Err(ZdbError::UnexpectedEof {
                    context: "reading next entry".to_string(),
                    offset: Some(offset),
                    key: None,
                    expected_bytes: Some(1),
                    got_bytes: Some(0),
                }
                .into()))
            }
        }

        if peek[0] == TAG_EOF {
            self.done = true;
            return None;
        }

        // Read the key length (varint or u32).
        let klen = if self.version.uses_varint() {
            // V3: the first byte has already been read into `peek[0]`.
            // Use a helper reader to read the continuation bytes.
            let mut combined = std::io::Cursor::new([peek[0]]);
            let partial = varint::read_varint(&mut combined);

            if let Ok(len) = partial {
                len
            } else {
                let combined_reader = std::io::Cursor::new([peek[0]]).chain(&mut self.inner);

                match varint::read_varint(&mut std::io::BufReader::new(combined_reader)) {
                    Ok(len) => len,
                    Err(e) => return Some(Err(e)),
                }
            }
        } else {
            // V1/V2: fixed u32.
            let mut len_buf = [0u8; 4];
            len_buf[0] = peek[0];
            if self.inner.read_exact(&mut len_buf[1..]).is_err() {
                return Some(Err(ZdbError::UnexpectedEof {
                    context: "reading key length".to_string(),
                    offset: Some(offset),
                    key: None,
                    expected_bytes: Some(4),
                    got_bytes: Some(1),
                }
                .into()));
            }
            self.bytes_read += 3;
            u32::from_be_bytes(len_buf)
        };

        // Validate the key length.
        if klen > MAX_STRING_SIZE {
            return Some(Err(ZdbError::SizeLimit {
                what: "Key".to_string(),
                size: u64::from(klen),
                limit: u64::from(MAX_STRING_SIZE),
                offset: Some(offset),
                key: None,
            }
            .into()));
        }

        let mut kb = vec![0; klen as usize];

        if let Err(e) = self.inner.read_exact(&mut kb) {
            return Some(Err(ZdbError::from(e).into()));
        }

        self.bytes_read += u64::from(klen);

        let key = Sds::from_vec(kb);
        let key_str = String::from_utf8_lossy(key.as_bytes()).to_string();

        // Read the value.
        match read_value_with_version(&mut self.inner, self.version, Some(&key_str), offset) {
            Ok(v) => Some(Ok((key, v))),
            Err(e) => {
                if let Some(zdb_err) = e.downcast_ref::<ZdbError>() {
                    let updated = zdb_err.clone().with_key(&key_str);
                    return Some(Err(updated.into()));
                }
                Some(Err(e))
            }
        }
    }
}

/// Deserializes a [`Value`] from a binary stream using the current format
/// version.
///
/// # Errors
///
/// Returns an error if the value tag is invalid, the input ends prematurely,
/// a size limit is exceeded, or the payload fails to decode.
pub fn read_value<R: Read>(r: &mut R) -> ZumicResult<Value> {
    read_value_with_version(r, FormatVersion::current(), None, 0)
}

/// Deserializes a value with an explicit format version and context.
///
/// # Errors
///
/// Returns an error if the value tag is invalid, the input ends prematurely,
/// a size limit is exceeded, or the payload fails to decode.
pub fn read_value_with_version<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let tag = r.read_u8().map_err(|_| ZdbError::UnexpectedEof {
        context: "reading value tag".to_string(),
        offset: Some(offset),
        key: key.map(str::to_string),
        expected_bytes: Some(1),
        got_bytes: Some(0),
    })?;

    let result = match tag {
        TAG_STR => read_string_value(r, version, key, offset),
        TAG_INT => read_int_value(r, version, key, offset),
        TAG_FLOAT => read_float_value(r, version, key, offset),
        TAG_BOOL => read_bool_value(r, version, key, offset),
        TAG_NULL => Ok(Value::Null),
        TAG_COMPRESSED => read_compressed_value(r, version, key, offset),
        TAG_HASH => read_hash_value(r, version, key, offset),
        TAG_ZSET => read_zset_value(r, version, key, offset),
        TAG_SET => read_set_value(r, version, key, offset),
        TAG_HLL => read_hll_value(r, version, key, offset),
        TAG_ARRAY => read_array_value(r, version, key, offset),
        TAG_BITMAP => read_bitmap_value(r, version, key, offset),

        other => Err(ZdbError::InvalidTag {
            tag: other,
            offset: Some(offset),
            key: key.map(str::to_string),
            valid_tags: vec![
                TAG_STR,
                TAG_INT,
                TAG_FLOAT,
                TAG_BOOL,
                TAG_NULL,
                TAG_COMPRESSED,
                TAG_HASH,
                TAG_ZSET,
                TAG_SET,
                TAG_HLL,
                TAG_ARRAY,
                TAG_BITMAP,
            ],
        }
        .into()),
    };

    result.map_err(|e| {
        if let Some(zdb_err) = e.downcast_ref::<ZdbError>() {
            if let Some(k) = key {
                let updated = zdb_err.clone().with_key(k);

                return updated.into();
            }
        }
        e
    })
}

/// `read_dump` (legacy wrapper) retained for backward compatibility.
///
/// # Errors
///
/// Returns an error if the dump is too small, has an invalid magic number or
/// version, fails CRC validation, or contains a corrupt value.
pub fn read_dump<R: Read>(r: &mut R) -> ZumicResult<Vec<(Sds, Value)>> {
    read_dump_with_version(r, FormatVersion::current())
}

/// Attempts a streaming-safe dump read from a file (without `read_to_end()`).
///
/// For files, reads the body (`file_len` - 4) through a [`Crc32Read`], parses
/// it, then verifies the trailing CRC.
///
/// # Errors
///
/// Returns an error if the file cannot be opened or read, is too small, fails
/// CRC validation, or contains invalid data.
pub fn read_dump_streaming_file(path: &str) -> ZumicResult<Vec<(Sds, Value)>> {
    let mut file = File::open(path).context("Failed ti open dump file")?;
    let file_size = file
        .metadata()
        .context("Failed to read file metadata")?
        .len();

    ensure!(
        file_size >= 8,
        ZdbError::FileTooSmall {
            size: file_size,
            minimum: 8
        }
    );

    let body_len = file_size - 4;

    // Create a `take` over a clone of the file so the main position is not
    // moved.
    let take = file
        .try_clone()
        .context("Failed to clone file handle")?
        .take(body_len);
    let crc_reader = Crc32Read::new(take);

    // Parse through the streaming parser (the parser adds a `BufReader`).
    let mut parser = StreamingParser::new(crc_reader);
    let mut handler = CollectHandler::new();

    parser.parse(&mut handler)?;

    // Extract the inner reader to obtain the computed CRC.
    let buf_reader = parser.into_inner();
    let crc_wrapped = buf_reader.into_inner();
    let (_take_back, computed_crc) = crc_wrapped.into_inner_and_finalize();

    // Read the recorded CRC from the end of the file.
    file.seek(SeekFrom::End(-4))
        .context("Failed to seek to CRC")?;

    let recorded_crc = file.read_u32::<BigEndian>().context("Failed to read CRC")?;

    ensure!(
        computed_crc == recorded_crc,
        ZdbError::CrcMismatch {
            computed: computed_crc,
            recorded: recorded_crc,
            offset: Some(file_size - 4),
        }
    );

    Ok(handler.into_items())
}

/// Reads a dump with an explicitly specified reader version.
///
/// Uses a streaming-first approach where possible; for non-seekable streams it
/// falls back to the legacy (`read_to_end`) path to preserve behavior.
///
/// # Errors
///
/// Returns an error if the dump is too small, has an invalid magic number or
/// version, fails CRC validation, or contains invalid data.
pub fn read_dump_with_version<R: Read>(
    r: &mut R,
    reader_version: FormatVersion,
) -> ZumicResult<Vec<(Sds, Value)>> {
    let mut data = Vec::new();
    r.read_to_end(&mut data)
        .context("Failed to read dump data")?;

    ensure!(
        data.len() >= 8,
        ZdbError::FileTooSmall {
            size: data.len() as u64,
            minimum: 8
        }
    );

    let body_len = data.len() - 4;
    let (body, crc_bytes) = data.split_at(body_len);
    let recorded_crc = (&crc_bytes[..4])
        .read_u32::<BigEndian>()
        .context("Failed to read CRC")?;

    let mut hasher = Hasher::new();
    hasher.update(body);
    let computed_crc = hasher.finalize();

    ensure!(
        computed_crc == recorded_crc,
        ZdbError::CrcMismatch {
            computed: computed_crc,
            recorded: recorded_crc,
            offset: Some(body_len as u64)
        }
    );

    // Try streaming parsing of the body (cursor).
    let body_vec = body.to_vec();
    {
        {
            let cursor = io::Cursor::new(body_vec.clone());
            let mut parser = StreamingParser::new_with_version(cursor, reader_version);

            let mut handler = CollectHandler::new();
            if parser.parse(&mut handler).is_ok() {
                return Ok(handler.into_items());
            }
        }
    }

    // Fallback: legacy parsing (count-based).
    {
        let mut cursor = io::Cursor::new(body_vec);
        // Read the magic number.
        let mut magic = [0u8; 3];
        cursor
            .read_exact(&mut magic)
            .context("Failed to read magic")?;

        ensure!(
            &magic == FILE_MAGIC,
            ZdbError::InvalidMagic {
                expected: *FILE_MAGIC,
                got: magic
            }
        );

        // Read and validate the version.
        let version_byte = cursor.read_u8().context("Failed to read version")?;
        let dump_version = FormatVersion::try_from(version_byte).map_err(|_| {
            ZdbError::Version(ZdbVersionError::UnsupportedVersion {
                found: version_byte,
                supported: vec![0, 1, 2, 3],
                offset: Some(3),
                key: None,
            })
        })?;

        let _compat = VersionUtils::validate_compatibility(reader_version, dump_version)
            .map_err(ZdbError::from)?;

        // Read the item count.
        let count = read_length(&mut cursor, dump_version)?;

        ensure!(
            count <= MAX_COLLECTION_SIZE,
            ZdbError::SizeLimit {
                what: "Dump item count".to_string(),
                size: u64::from(count),
                limit: u64::from(MAX_COLLECTION_SIZE),
                offset: Some(4),
                key: None
            }
        );

        let mut items = Vec::with_capacity(count as usize);

        for i in 0..count {
            let offset = cursor.position();
            let klen = read_length(&mut cursor, dump_version)
                .with_context(|| format!("Failed to read key length for item {i}"))?;

            ensure!(
                klen <= MAX_STRING_SIZE,
                ZdbError::SizeLimit {
                    what: "Key length".to_string(),
                    size: u64::from(klen),
                    limit: u64::from(MAX_STRING_SIZE),
                    offset: Some(offset),
                    key: None
                }
            );

            let mut kb = vec![0u8; klen as usize];

            cursor
                .read_exact(&mut kb)
                .with_context(|| format!("Failed to read key bytes for item {i}"))?;

            let key = Sds::from_vec(kb);
            let key_str = String::from_utf8_lossy(key.as_bytes()).to_string();

            let val = read_value_with_version(&mut cursor, dump_version, Some(&key_str), offset)
                .with_context(|| format!("Failed to read value for key '{key_str}'"))?;

            items.push((key, val));
        }

        Ok(items)
    }
}

/// Skips a value without deserializing it (for filters and counters).
///
/// Does not allocate memory for the value; it simply skips bytes.
///
/// Note: for [`TAG_COMPRESSED`] the compressed blob is skipped without being
/// decompressed.
///
/// # Errors
///
/// Returns an error if the tag is invalid or the input ends prematurely.
pub fn skip_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
) -> ZumicResult<()> {
    let tag = r.read_u8().context("Failed to read tag for skip")?;

    match tag {
        TAG_NULL => Ok(()),
        TAG_BOOL => {
            r.read_u8().context("Failed to skip bool value")?;

            Ok(())
        }
        TAG_INT => {
            r.read_i64::<BigEndian>()
                .context("Failed to skip int value")?;

            Ok(())
        }
        TAG_FLOAT => {
            r.read_f64::<BigEndian>()
                .context("Failed to skip float value")?;

            Ok(())
        }
        TAG_ARRAY => {
            let count = read_length(r, version)?;
            for _ in 0..count {
                skip_value(r, version)?;
            }

            Ok(())
        }
        TAG_HASH => {
            let count = read_length(r, version)?;
            for _ in 0..count {
                let key_len = u64::from(read_length(r, version)?);
                skip_bytes(r, key_len)?;
                skip_value(r, version)?;
            }

            Ok(())
        }
        TAG_SET => {
            let count = read_length(r, version)?;
            for _ in 0..count {
                let elem_len = u64::from(read_length(r, version)?);

                skip_bytes(r, elem_len)?;
            }

            Ok(())
        }
        TAG_ZSET => {
            let count = read_length(r, version)?;
            for _ in 0..count {
                let key_len = u64::from(read_length(r, version)?);

                skip_bytes(r, key_len)?;

                match version {
                    FormatVersion::Legacy => {
                        r.read_f32::<BigEndian>()
                            .context("Failed to skip zset score (f32)")?;
                    }
                    FormatVersion::V1 | FormatVersion::V2 | FormatVersion::V3 => {
                        r.read_f64::<BigEndian>()
                            .context("Failed to skip zset score (f64)")?;
                    }
                }
            }

            Ok(())
        }
        TAG_STR | TAG_COMPRESSED | TAG_HLL | TAG_BITMAP => {
            let len = u64::from(read_length(r, version)?);

            skip_bytes(r, len)?;

            Ok(())
        }
        other => Err(ZdbError::InvalidTag {
            tag: other,
            offset: None,
            key: None,
            valid_tags: vec![
                TAG_STR,
                TAG_INT,
                TAG_FLOAT,
                TAG_BOOL,
                TAG_NULL,
                TAG_COMPRESSED,
                TAG_HASH,
                TAG_ZSET,
                TAG_SET,
                TAG_HLL,
                TAG_ARRAY,
                TAG_BITMAP,
            ],
        }
        .into()),
    }
}

/// Reads a string value: a length prefix followed by the raw bytes.
fn read_string_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let len = read_length(r, version)?;

    ensure!(
        len <= MAX_STRING_SIZE,
        ZdbError::SizeLimit {
            what: "String".to_string(),
            size: u64::from(len),
            limit: u64::from(MAX_STRING_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string)
        }
    );

    let mut buf = vec![0; len as usize];
    r.read_exact(&mut buf)
        .context("Failed to read string bytes")?;
    Ok(Value::Str(Sds::from_vec(buf)))
}

/// Reads a signed 64-bit integer value.
fn read_int_value<R: Read>(
    r: &mut R,
    _version: FormatVersion,
    _key: Option<&str>,
    _offset: u64,
) -> ZumicResult<Value> {
    let i = r
        .read_i64::<BigEndian>()
        .context("Failed to read int value")?;
    Ok(Value::Int(i))
}

/// Reads a 64-bit floating-point value.
fn read_float_value<R: Read>(
    r: &mut R,
    _version: FormatVersion,
    _key: Option<&str>,
    _offset: u64,
) -> ZumicResult<Value> {
    let f = r
        .read_f64::<BigEndian>()
        .context("Failed to read float value")?;
    Ok(Value::Float(f))
}

/// Reads a boolean value encoded as a single byte.
fn read_bool_value<R: Read>(
    r: &mut R,
    _version: FormatVersion,
    _key: Option<&str>,
    _offset: u64,
) -> ZumicResult<Value> {
    let b = r.read_u8().context("Failed to read bool value")? != 0;
    Ok(Value::Bool(b))
}

/// Reads a Zstd-compressed, length-prefixed value and decodes the inner value.
fn read_compressed_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let len = read_length(r, version)?;

    ensure!(
        len > 0,
        ZdbError::CompressionError {
            operation: zumic_error::CompressionOp::Decompress,
            reason: "Compressed block cannot be empty".to_string(),
            offset: Some(offset),
            key: key.map(str::to_string),
            compressed_size: Some(len)
        }
    );

    ensure!(
        len <= MAX_COMPRESSED_SIZE,
        ZdbError::SizeLimit {
            what: "Compressed data".to_string(),
            size: u64::from(len),
            limit: u64::from(MAX_COMPRESSED_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string)
        }
    );

    let limited = r.take(u64::from(len));

    let decoder = zstd::stream::Decoder::new(limited).map_err(|e| ZdbError::CompressionError {
        operation: zumic_error::CompressionOp::Decompress,
        reason: format!("zstd decoder error: {e}"),
        offset: Some(offset),
        key: key.map(str::to_string),
        compressed_size: Some(len),
    })?;

    let mut boxed_reader: Box<dyn Read> = Box::new(std::io::BufReader::new(decoder));

    let val = read_value_with_version(&mut boxed_reader.as_mut(), version, key, offset)
        .context("Failed to read compressed value")?;

    std::io::copy(&mut boxed_reader.as_mut(), &mut std::io::sink())
        .context("Failed to drain compressed stream")?;

    Ok(val)
}

/// Reads a hash value as a sequence of string key-value pairs.
fn read_hash_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let n = read_length(r, version)?;

    ensure!(
        n <= MAX_COLLECTION_SIZE,
        ZdbError::SizeLimit {
            what: "Hash".to_string(),
            size: u64::from(n),
            limit: u64::from(MAX_COLLECTION_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string)
        }
    );

    let mut map = SmartHash::new();

    for i in 0..n {
        let klen = read_length(r, version)
            .with_context(|| format!("Failed to read hash key length at index {i}"))?;

        ensure!(
            klen <= MAX_STRING_SIZE,
            ZdbError::SizeLimit {
                what: format!("Hash key at index {i}"),
                size: u64::from(klen),
                limit: u64::from(MAX_STRING_SIZE),
                offset: Some(offset),
                key: key.map(str::to_string)
            }
        );

        let mut kb = vec![0; klen as usize];

        r.read_exact(&mut kb)
            .with_context(|| format!("Failed to read hash key bytes at index {i}"))?;

        let entry_key = Sds::from_vec(kb);
        let entry_key_str = String::from_utf8_lossy(entry_key.as_bytes()).to_string();

        let raw = read_value_with_version(r, version, Some(&entry_key_str), offset).with_context(
            || format!("Failed to read hash value at index {i} (entry key: {entry_key_str})"),
        )?;

        let Value::Str(val) = raw else {
            return Err(ZdbError::ParseError {
                structure: "Hash".to_string(),
                reason: format!(
                    "Expected Str for Hash value at index {i} (entry key: {entry_key_str})",
                ),
                offset: Some(offset),
                key: key.map(str::to_string),
            }
            .into());
        };

        map.insert(entry_key, val);
    }

    Ok(Value::Hash(map))
}

/// Reads a sorted-set value as member/score pairs.
fn read_zset_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let n = read_length(r, version)?;

    ensure!(
        n <= MAX_COLLECTION_SIZE,
        ZdbError::SizeLimit {
            what: "Zset".to_string(),
            size: u64::from(n),
            limit: u64::from(MAX_COLLECTION_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string)
        }
    );

    let mut dict = Dict::new();
    let mut sorted = SkipList::new();

    for i in 0..n {
        let klen = read_length(r, version)
            .with_context(|| format!("Failed to read zset key length at index {i}"))?;

        ensure!(
            klen <= MAX_STRING_SIZE,
            ZdbError::SizeLimit {
                what: format!("ZSet key at index {i}"),
                size: u64::from(klen),
                limit: u64::from(MAX_STRING_SIZE),
                offset: Some(offset),
                key: key.map(str::to_string)
            }
        );

        let mut kb = vec![0; klen as usize];

        r.read_exact(&mut kb)
            .with_context(|| format!("Failed to read zset key bytes at index {i}"))?;
        let member = Sds::from_vec(kb);

        let score = match version {
            FormatVersion::Legacy => f64::from(
                r.read_f32::<BigEndian>()
                    .with_context(|| format!("Failed to read zset score (f32) at index {i}"))?,
            ),
            FormatVersion::V1 | FormatVersion::V2 | FormatVersion::V3 => r
                .read_f64::<BigEndian>()
                .with_context(|| format!("Failed to read zset score (f64) at index {i}"))?,
        };

        dict.insert(member.clone(), score)
            .map_err(|e| ZdbError::ParseError {
                structure: "ZSet".to_string(),
                reason: format!("Failed to insert zset key at index {i}: {e}"),
                offset: Some(offset),
                key: key.map(str::to_string),
            })?;
        sorted.insert(OrderedFloat(score), member);
    }

    Ok(Value::ZSet { dict, sorted })
}

/// Reads a set value as a sequence of strings.
fn read_set_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let n = read_length(r, version)?;

    ensure!(
        n <= MAX_COLLECTION_SIZE,
        ZdbError::SizeLimit {
            what: "Set".into(),
            size: u64::from(n),
            limit: u64::from(MAX_COLLECTION_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string),
        }
    );

    let mut set = HashSet::new();

    for i in 0..n {
        let klen = read_length(r, version)
            .with_context(|| format!("Failed to read set element length at index {i}"))?;

        ensure!(
            klen <= MAX_STRING_SIZE,
            ZdbError::SizeLimit {
                what: format!("Set element at index {i}"),
                size: u64::from(klen),
                limit: u64::from(MAX_STRING_SIZE),
                offset: Some(offset),
                key: key.map(str::to_string)
            }
        );

        let mut kb = vec![0; klen as usize];

        r.read_exact(&mut kb)
            .with_context(|| format!("Failed to read set element bytes at index {i}"))?;
        set.insert(Sds::from_vec(kb));
    }

    Ok(Value::Set(set))
}

/// Reads a [`HyperLogLog`] value and reconstructs it with dense encoding.
fn read_hll_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let n = read_length(r, version)?;

    match version {
        FormatVersion::Legacy => {
            ensure!(
                n <= DENSE_SIZE as u32,
                ZdbError::SizeLimit {
                    what: "HLL (legasy)".to_string(),
                    size: u64::from(n),
                    limit: DENSE_SIZE as u64,
                    offset: Some(offset),
                    key: key.map(str::to_string)
                }
            );
        }
        FormatVersion::V1 | FormatVersion::V2 | FormatVersion::V3 => {
            ensure!(
                n <= DENSE_SIZE as u32 * 2,
                ZdbError::SizeLimit {
                    what: "HLL".to_string(),
                    size: u64::from(n),
                    limit: (DENSE_SIZE * 2) as u64,
                    offset: Some(offset),
                    key: key.map(str::to_string)
                }
            );
        }
    }

    let mut regs = vec![0u8; n as usize];

    r.read_exact(&mut regs).context("Failed to read HLL data")?;

    // Create a dense array and copy the read bits.
    let mut data = [0u8; DENSE_SIZE];
    let to_copy = std::cmp::min(regs.len(), DENSE_SIZE);

    data[..to_copy].copy_from_slice(&regs[..to_copy]);

    // Convert to `HllDense` and return a new `Hll` with dense encoding.
    let dense = HllDense {
        data: data.to_vec(),
    };
    let hll = Hll {
        encoding: HllEncoding::Dense(Box::new(dense)),
        version: SERIALIZATION_VERSION,
        hasher: MurmurHasher::default(),
    };

    Ok(Value::HyperLogLog(Box::new(hll)))
}

/// Reads an array value as a sequence of nested values.
fn read_array_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let len = read_length(r, version)?;

    ensure!(
        len <= MAX_COLLECTION_SIZE,
        ZdbError::SizeLimit {
            what: "Array".to_string(),
            size: u64::from(len),
            limit: u64::from(MAX_COLLECTION_SIZE),
            offset: Some(offset),
            key: key.map(str::to_string)
        }
    );

    let mut items = Vec::with_capacity(len as usize);

    for i in 0..len {
        let item = read_value_with_version(r, version, key, offset)
            .with_context(|| format!("Failed to read array element at index {i}"))?;

        items.push(item);
    }

    Ok(Value::Array(items))
}

/// Reads a bitmap value as raw bytes.
fn read_bitmap_value<R: Read>(
    r: &mut R,
    version: FormatVersion,
    key: Option<&str>,
    offset: u64,
) -> ZumicResult<Value> {
    let byte_len = read_length(r, version)?;

    match version {
        FormatVersion::Legacy => {
            ensure!(
                byte_len <= 1024 * 1024,
                ZdbError::SizeLimit {
                    what: "Bitmap (legacy)".to_string(),
                    size: u64::from(byte_len),
                    limit: 1024 * 1024,
                    offset: Some(offset),
                    key: key.map(str::to_string)
                }
            );
        }
        FormatVersion::V1 | FormatVersion::V2 | FormatVersion::V3 => {
            ensure!(
                byte_len <= MAX_BITMAP_SIZE,
                ZdbError::SizeLimit {
                    what: "Bitmap".to_string(),
                    size: u64::from(byte_len),
                    limit: u64::from(MAX_BITMAP_SIZE),
                    offset: Some(offset),
                    key: key.map(str::to_string)
                }
            );
        }
    }

    let mut buf = vec![0u8; byte_len as usize];

    r.read_exact(&mut buf)
        .context("Failed to read bitmap data")?;

    let mut bmp = Bitmap::new();

    bmp.bytes = buf;

    Ok(Value::Bitmap(bmp))
}

/// Skips `n` bytes without allocating or deserializing them (read and discard).
///
/// # Errors
///
/// Returns an `UnexpectedEof` error if the stream has fewer than `n` bytes
/// remaining.
fn skip_bytes<R: Read>(
    r: &mut R,
    mut n: u64,
) -> ZumicResult<()> {
    let mut buf = [0u8; 8 * 1024];

    while n > 0 {
        let to_read = std::cmp::min(n, buf.len() as u64) as usize;
        let read = r
            .read(&mut buf[..to_read])
            .context("Failed to skip bytes")?;

        if read == 0 {
            // EOF before the expected length means the file is truncated.
            return Err(ZdbError::UnexpectedEof {
                context: "slipping bytes".to_string(),
                offset: None,
                key: None,
                expected_bytes: Some(n),
                got_bytes: Some(0),
            }
            .into());
        }
        n -= read as u64;
    }

    Ok(())
}

/// Reads a length: a big-endian `u32` (V1/V2) or a varint (V3).
///
/// # Errors
///
/// Returns an error if the length prefix cannot be read or is not a valid
/// varint for the active format version.
#[inline]
fn read_length<R: Read>(
    r: &mut R,
    version: FormatVersion,
) -> ZumicResult<u32> {
    if version.uses_varint() {
        varint::read_varint(r).context("Failed to read varint length") // V3
    } else {
        r.read_u32::<BigEndian>()
            .context("Failed to read fixed length") // V1/V2
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::engine::{compress_block, write_dump, write_stream};

    // Используем V1 для всех тестов, где мы вручную пишем 4-байтовые BE длины,
    // потому что V3 ожидает varint-encoding.
    const LEGACY: FormatVersion = FormatVersion::V1;

    #[test]
    fn test_read_str() {
        let s = b"hello";
        let mut data = Vec::new();

        data.push(TAG_STR);
        data.extend(&(s.len() as u32).to_be_bytes());
        data.extend(s);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Str(Sds::from_vec(b"hello".to_vec())));
    }

    #[test]
    fn test_read_empty_str() {
        let mut data = vec![TAG_STR];

        data.extend(&(0u32).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Str(Sds::from_vec(Vec::new())));
    }

    #[test]
    fn test_read_int() {
        let i = -123_456i64;
        let mut data = Vec::new();

        data.push(TAG_INT);
        data.extend(&i.to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Int(i));
    }

    #[test]
    fn test_read_float() {
        use std::f64::consts::PI;

        let f = PI;
        let mut data = Vec::new();

        data.push(TAG_FLOAT);
        data.extend(&f.to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::Float(v) => assert!((v - f).abs() < 1e-10),
            _ => panic!("Expected Value::Float"),
        }
    }

    #[test]
    fn test_read_bool_true() {
        let data = vec![TAG_BOOL, 1];
        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Bool(true));
    }

    #[test]
    fn test_read_bool_false() {
        let data = vec![TAG_BOOL, 0];
        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Bool(false));
    }

    #[test]
    fn test_read_null() {
        let data = vec![TAG_NULL];
        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Null);
    }

    #[test]
    fn test_read_hash_empty() {
        let mut data = Vec::new();

        data.push(TAG_HASH);
        data.extend(&(0u32).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::Hash(map) => assert!(map.is_empty()),
            _ => panic!("Expected Value::Hash"),
        }
    }

    #[test]
    fn test_read_hash_with_one_entry() {
        let key = b"key";
        let val_str = b"val";
        let mut data = Vec::new();

        data.push(TAG_HASH);
        data.extend(&(1u32).to_be_bytes()); // 1 элемент
                                            // ключ
        data.extend(&(key.len() as u32).to_be_bytes());
        data.extend(key);
        // значение - строка
        data.push(TAG_STR);
        data.extend(&(val_str.len() as u32).to_be_bytes());
        data.extend(val_str);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::Hash(m) => {
                assert_eq!(m.len(), 1);
                assert_eq!(
                    m.get(&Sds::from_vec(key.to_vec())).unwrap(),
                    &Sds::from_vec(val_str.to_vec())
                );
            }
            _ => panic!("Expected Value::Hash"),
        }
    }

    #[test]
    fn test_read_hash_value_not_str_error() {
        let key = b"key";
        let mut data = Vec::new();

        data.push(TAG_HASH);
        data.extend(&(1u32).to_be_bytes());
        // ключ
        data.extend(&(key.len() as u32).to_be_bytes());
        data.extend(key);
        // значение - INT, а должно быть STR
        data.push(TAG_INT);
        data.extend(&(123i64).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let err = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap_err();
        // Извлекаем ZdbError
        let zdb_err = err.downcast_ref::<ZdbError>().expect("Expected ZdbError");
        // Конвертируем в std::io::Error, чтобы проверить kind()
        let io_err: std::io::Error = zdb_err.clone().into();

        assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(io_err.to_string().contains("Expected Str for Hash value"));
    }

    #[test]
    fn test_read_zset_empty() {
        let mut data = Vec::new();

        data.push(TAG_ZSET);
        data.extend(&(0u32).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::ZSet { dict, sorted } => {
                assert_eq!(dict.len(), 0);
                assert_eq!(sorted.len(), 0);
            }
            _ => panic!("Expected Value::ZSet"),
        }
    }

    #[test]
    fn test_read_zset_with_entries() {
        let key1 = b"key1";
        let key2 = b"key2";
        let score1 = 10.5f64;
        let score2 = -3.0f64;
        let mut data = Vec::new();

        data.push(TAG_ZSET);
        data.extend(&(2u32).to_be_bytes());
        // Первый элемент
        data.extend(&(key1.len() as u32).to_be_bytes());
        data.extend(key1);
        data.extend(&score1.to_be_bytes());
        // Второй элемент
        data.extend(&(key2.len() as u32).to_be_bytes());
        data.extend(key2);
        data.extend(&score2.to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::ZSet { dict, sorted } => {
                assert_eq!(dict.len(), 2);
                assert_eq!(dict.get(&Sds::from_vec(key1.to_vec())), Some(&score1));
                assert_eq!(dict.get(&Sds::from_vec(key2.to_vec())), Some(&score2));
                assert_eq!(sorted.len(), 2);
            }
            _ => panic!("Expected Value::ZSet"),
        }
    }

    #[test]
    fn test_read_set_empty() {
        let mut data = Vec::new();

        data.push(TAG_SET);
        data.extend(&(0u32).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::Set(set) => assert!(set.is_empty()),
            _ => panic!("Expected Value::Set"),
        }
    }

    #[test]
    fn test_read_set_with_entries() {
        let elems: &[&[u8]] = &[b"one", b"two", b"three"];
        let mut data = Vec::new();

        data.push(TAG_SET);
        data.extend(&(elems.len() as u32).to_be_bytes());

        for &e in elems {
            data.extend(&(e.len() as u32).to_be_bytes());
            data.extend(e);
        }

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::Set(set) => {
                assert_eq!(set.len(), elems.len());
                for &e in elems {
                    assert!(set.contains(&Sds::from_vec(e.to_vec())));
                }
            }
            _ => panic!("Expected Value::Set"),
        }
    }

    #[test]
    fn test_read_hll_with_less_than_dense_size() {
        let n = 2usize; // меньше DENSE_SIZE
        let regs = vec![1u8, 2u8];
        let mut data = Vec::new();

        data.push(TAG_HLL);
        data.extend(&(n as u32).to_be_bytes());
        data.extend(&regs);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::HyperLogLog(hll) => match &hll.encoding {
                HllEncoding::Dense(dense) => {
                    assert_eq!(dense.data[0], 1);
                    assert_eq!(dense.data[1], 2);
                    for byte in dense.data.iter().take(DENSE_SIZE).skip(2) {
                        assert_eq!(*byte, 0);
                    }
                }
                HllEncoding::Sparse(_) => panic!("Expected HLL with Dense encoding"),
            },
            _ => panic!("Expected Value::HyperLogLog"),
        }
    }

    #[test]
    fn test_read_hll_with_exact_dense_size() {
        let regs = vec![7u8; DENSE_SIZE];
        let mut data = Vec::new();

        data.push(TAG_HLL);
        data.extend(&(DENSE_SIZE as u32).to_be_bytes());
        data.extend(&regs);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        match val {
            Value::HyperLogLog(hll) => match &hll.encoding {
                HllEncoding::Dense(dense) => {
                    assert_eq!(dense.data.len(), DENSE_SIZE);

                    for &b in &dense.data {
                        assert_eq!(b, 7);
                    }
                }
                HllEncoding::Sparse(_) => panic!("Expected HLL with Dense encoding"),
            },
            _ => panic!("Expected Value::HyperLogLog"),
        }
    }

    #[test]
    fn test_read_unknown_tag_error() {
        let data = vec![255];
        let mut cursor = Cursor::new(data);
        let err =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap_err();
        let zdb_err = err.downcast_ref::<ZdbError>().expect("Expected ZdbError");
        let io_err: std::io::Error = zdb_err.clone().into();

        assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(io_err.to_string().contains("tag") || io_err.to_string().contains("Unknown"));
    }

    #[test]
    fn test_read_compressed_str() {
        let raw =
            b"some longer string that will be compressed because length > MIN_COMPRESSION_SIZE";
        let mut inner = Vec::new();

        inner.push(TAG_STR);
        inner.extend(&(raw.len() as u32).to_be_bytes());
        inner.extend(raw);

        let mut compressed = compress_block(&inner).expect("compress failed");

        if compressed.is_empty() {
            // на всякий случай: если compress_block по каким-то настройкам
            // вернул пусто, сожмём через zstd напрямую (fallback).
            compressed = zstd::bulk::compress(&inner, 0).expect("zstd compress fallback failed");
        }

        let mut data = Vec::new();

        data.push(TAG_COMPRESSED);
        data.extend(&(compressed.len() as u32).to_be_bytes());
        data.extend(&compressed);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(val, Value::Str(Sds::from_vec(raw.to_vec())));
    }

    #[test]
    fn test_read_array() {
        let mut data = Vec::new();

        data.push(TAG_ARRAY);
        data.extend(&(2u32).to_be_bytes());
        data.push(TAG_INT);
        data.extend(&5i64.to_be_bytes());
        data.push(TAG_STR);

        let s = b"x";

        data.extend(&(s.len() as u32).to_be_bytes());
        data.extend(s);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        assert_eq!(
            val,
            Value::Array(vec![Value::Int(5), Value::Str(Sds::from_str("x"))])
        );
    }

    #[test]
    fn test_read_bitmap() {
        let mut data = Vec::new();

        data.push(TAG_BITMAP);
        data.extend(&(3u32).to_be_bytes());
        data.extend(&[1u8, 2, 3]);

        let mut cursor = Cursor::new(data);
        let val = read_value_with_version(&mut cursor, LEGACY, None, 0).unwrap();

        if let Value::Bitmap(bm) = val {
            assert_eq!(bm.as_bytes(), &[1, 2, 3]);
        } else {
            panic!("Expected Bitmap");
        }
    }

    // ----- tests that rely on write_dump / write_stream: keep using real API
    // -----

    #[test]
    fn test_read_dump_bad_magic() {
        let mut buf = Vec::new();

        buf.extend(b"BAD");
        buf.push(FormatVersion::V1 as u8);
        buf.extend(&0u32.to_be_bytes());
        buf.extend(&0u32.to_be_bytes());

        let err = read_dump(&mut &buf[..]).unwrap_err();

        assert_ne!(err.to_string(), "");
    }

    #[test]
    fn test_read_dump_wrong_version() {
        let mut buf = Vec::new();

        buf.extend(FILE_MAGIC);
        buf.push((FormatVersion::V2 as u8) + 1);
        buf.extend(&0u32.to_be_bytes());

        let err = read_dump(&mut &buf[..]).unwrap_err();

        assert_ne!(err.to_string(), "");
    }

    #[test]
    fn test_stream_roundtrip() {
        let items = vec![
            (Sds::from_str("a"), Value::Int(1)),
            (Sds::from_str("b"), Value::Str(Sds::from_str("c"))),
        ];
        let mut buf = Vec::new();

        write_stream(&mut buf, items.clone().into_iter()).unwrap();

        let reader = StreamReader::new(&buf[..]).unwrap();
        let got: Vec<_> = reader.map(|res| res.unwrap()).collect();

        assert_eq!(got, items);
    }

    #[test]
    fn test_stream_empty() {
        let mut buf = Vec::new();

        write_stream(&mut buf, Vec::<(Sds, Value)>::new().into_iter()).unwrap();

        let mut reader = StreamReader::new(&buf[..]).unwrap();

        assert!(reader.next().is_none());
    }

    #[test]
    fn doc_test_read_dump_crc_mismatch() {
        let items = vec![(Sds::from_str("key"), Value::Int(1))];
        let mut buf = Vec::new();

        write_dump(&mut buf, items.into_iter()).unwrap();

        let len = buf.len();

        buf[len - 1] ^= 0xFF;

        let err = read_dump(&mut &buf[..]).unwrap_err();
        let zdb_err = err.downcast_ref::<ZdbError>().expect("Expected ZdbError");
        let io_err: std::io::Error = zdb_err.clone().into();

        assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(io_err.to_string().to_lowercase().contains("crc"));
    }

    #[test]
    fn doc_test_dump_empty_crc() {
        let mut buf = Vec::new();

        write_dump(&mut buf, Vec::<(Sds, Value)>::new().into_iter()).unwrap();

        let got = read_dump(&mut &buf[..]).unwrap();

        assert_eq!(got, [] as [(Sds, Value); 0]);
    }

    #[test]
    fn doc_test_read_dump_too_small() {
        let err = read_dump(&mut &b"\x00\x01\x02"[..]).unwrap_err();
        let zdb_err = err.downcast_ref::<ZdbError>().expect("Expected ZdbError");
        let io_err: std::io::Error = zdb_err.clone().into();

        assert_eq!(io_err.kind(), std::io::ErrorKind::InvalidData);
        assert!(io_err.to_string().to_lowercase().contains("file too small"));
    }

    // Compressed-size limit tests (version-agnostic)
    #[test]
    fn test_reject_huge_compressed_size() {
        let malicious_input = vec![0x0D, 0xC9, 0xC9, 0xC9, 0xC9];
        let mut cursor = Cursor::new(&malicious_input);
        let result = read_value_with_version(&mut cursor, FormatVersion::V1, None, 0);

        assert!(result.is_err());
    }

    #[test]
    fn test_compressed_size_at_limit() {
        let mut data = Vec::new();

        data.push(TAG_COMPRESSED);
        data.extend(&MAX_COMPRESSED_SIZE.to_be_bytes());

        let mut cursor = Cursor::new(data);
        let result = read_value_with_version(&mut cursor, FormatVersion::V1, None, 0);

        assert!(result.is_err());
    }

    #[test]
    fn test_reject_over_limit_compressed() {
        let mut data = Vec::new();

        data.push(TAG_COMPRESSED);
        data.extend(&(MAX_COMPRESSED_SIZE + 1).to_be_bytes());

        let mut cursor = Cursor::new(data);
        let result = read_value_with_version(&mut cursor, FormatVersion::V1, None, 0);

        assert!(result.is_err());

        if let Err(e) = result {
            let err_msg = e.to_string().to_lowercase();

            assert!(
                err_msg.contains("compressed")
                    || err_msg.contains("size")
                    || err_msg.contains("too")
            );
        }
    }
}
