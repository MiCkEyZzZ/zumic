//! ZDB value and dump encoding.
//!
//! Writes [`Value`]s and dump/stream payloads in the ZDB binary format with
//! version-aware length encoding and optional Zstd compression.

use std::io::Write;

use byteorder::{BigEndian, WriteBytesExt};
use crc32fast::Hasher;
use zumic_error::{ResultExt, ZdbError, ZumicResult};

use super::{
    compress_block, should_compress, FormatVersion, FILE_MAGIC, TAG_ARRAY, TAG_BITMAP, TAG_BOOL,
    TAG_COMPRESSED, TAG_EOF, TAG_FLOAT, TAG_HASH, TAG_HLL, TAG_INT, TAG_LIST, TAG_NULL, TAG_SET,
    TAG_SSTREAM, TAG_STR, TAG_ZSET,
};
use crate::{
    database::{HllDense, HllEncoding},
    engine::varint,
    Sds, Value,
};

/// Serializes a value with automatic compression (as in the original code).
///
/// # Errors
///
/// Returns an error if compression fails or the value cannot be written.
pub fn write_value<W: Write>(
    w: &mut W,
    v: &Value,
) -> ZumicResult<()> {
    write_value_versioned(w, v, FormatVersion::current())
}

/// Serializes a value with an explicit format version and automatic
/// compression.
///
/// # Errors
///
/// Returns an error if compression fails or the value cannot be written.
pub fn write_value_versioned<W: Write>(
    w: &mut W,
    v: &Value,
    version: FormatVersion,
) -> ZumicResult<()> {
    let mut buf = Vec::new();
    write_value_inner(&mut buf, v, version)?;

    if should_compress(buf.len()) {
        let compressed = compress_block(&buf).map_err(|e| ZdbError::CompressionError {
            operation: zumic_error::CompressionOp::Compress,
            reason: format!("zstd compression failed: {e}"),
            offset: None,
            key: None,
            compressed_size: Some(buf.len() as u32),
        })?;

        w.write_u8(TAG_COMPRESSED)
            .context("Failed to write compressed tag")?;
        write_length(w, compressed.len() as u32, version)?;
        w.write_all(&compressed)
            .context("Failed to write compressed data")?;
        return Ok(());
    }

    w.write_all(&buf).context("Failed to write value data")?;

    Ok(())
}

/// Wrapper that writes without automatic compression by writing directly
/// through `write_value_inner`. Useful for streaming/writer-oriented paths.
///
/// # Errors
///
/// Returns an error if the value cannot be written.
pub fn write_value_no_compress<W: Write>(
    w: &mut W,
    v: &Value,
) -> ZumicResult<()> {
    write_value_inner(w, v, FormatVersion::current())
}

/// Writes a value directly to the given writer.
///
/// Performs no automatic compression and recurses into nested values.
///
/// # Errors
///
/// Returns an error if the value cannot be written.
#[allow(clippy::too_many_lines)]
pub fn write_value_inner<W: Write>(
    w: &mut W,
    v: &Value,
    version: FormatVersion,
) -> ZumicResult<()> {
    match v {
        Value::Str(s) => {
            w.write_u8(TAG_STR).context("Failed to write STR tag")?;
            let b = s.as_bytes();
            write_length(w, b.len() as u32, version)?;
            w.write_all(b).context("Failed to write string data")
        }
        Value::Int(i) => {
            w.write_u8(TAG_INT).context("Failed to write INT tag")?;
            w.write_i64::<BigEndian>(*i)
                .context("Failed to write int value")
        }
        Value::Float(f) => {
            w.write_u8(TAG_FLOAT).context("Failed to write FLOAT tag")?;
            w.write_f64::<BigEndian>(*f)
                .context("Failed to write float value")
        }
        Value::Bool(b) => {
            w.write_u8(TAG_BOOL).context("Failed to write BOOL tag")?;
            w.write_u8(u8::from(*b))
                .context("Failed to write bool value")
        }
        Value::Null => w.write_u8(TAG_NULL).context("Failed to write NULL tag"),
        Value::List(list) => {
            w.write_u8(TAG_LIST).context("Failed to write LIST tag")?;
            write_length(w, list.len() as u32, version)?;
            for item in list.iter() {
                write_value_inner(w, &Value::Str(item.clone()), version)?;
            }
            Ok(())
        }
        Value::Array(arr) => {
            w.write_u8(TAG_ARRAY).context("Failed to write ARRAY tag")?;
            write_length(w, arr.len() as u32, version)?;
            for item in arr {
                write_value_inner(w, item, version)?;
            }
            Ok(())
        }
        Value::Hash(hmap) => {
            w.write_u8(TAG_HASH).context("Failed to write HASH tag")?;
            write_length(w, hmap.len() as u32, version)?;
            for (field, val) in hmap.entries() {
                let fb = field.as_bytes();
                write_length(w, fb.len() as u32, version)?;
                w.write_all(fb).context("Failed to write hash key")?;

                w.write_u8(TAG_STR)
                    .context("Failed to write hash value STR tag")?;
                let vb = val.as_bytes();
                write_length(w, vb.len() as u32, version)?;
                w.write_all(vb).context("Failed to write hash value data")?;
            }
            Ok(())
        }
        Value::ZSet { dict, sorted } => {
            w.write_u8(TAG_ZSET).context("Failed to write ZSET tag")?;

            write_length(w, dict.len() as u32, version)?;

            for (score_wrapper, key) in sorted {
                let score = score_wrapper.into_inner();
                let kb = key.as_bytes();

                write_length(w, kb.len() as u32, version)?;

                w.write_all(kb).context("Failed to write zset key")?;
                w.write_f64::<BigEndian>(score)
                    .context("Failed to write zset score")?;
            }

            Ok(())
        }
        Value::Set(s) => {
            w.write_u8(TAG_SET).context("Failed to write SET tag")?;

            write_length(w, s.len() as u32, version)?;

            for member in s {
                let mb = member.as_bytes();

                write_length(w, mb.len() as u32, version)?;

                w.write_all(mb).context("Failed to write set member")?;
            }

            Ok(())
        }
        Value::HyperLogLog(hll) => {
            w.write_u8(TAG_HLL).context("Failed to write HLL tag")?;

            match &hll.encoding {
                HllEncoding::Dense(dense) => {
                    write_length(w, dense.data.len() as u32, version)?;

                    w.write_all(&dense.data)
                        .context("Failed to write HLL data")?;
                }
                HllEncoding::Sparse(sparse) => {
                    // NOTE: the dump format currently expects dense, so
                    // explicitly convert sparse -> dense.
                    let dense = HllDense::from_sparse(sparse);

                    write_length(w, dense.data.len() as u32, version)?;

                    w.write_all(&dense.data)
                        .context("Failed to write converted dense HLL data")?;
                }
            }

            Ok(())
        }
        Value::SStream(entries) => {
            w.write_u8(TAG_SSTREAM)
                .context("Failed to write SSTREAM tag")?;
            write_length(w, entries.len() as u32, version)?;

            for entry in entries {
                w.write_u64::<BigEndian>(entry.id.ms_time)
                    .context("Failed to write stream entry ms_time")?;
                w.write_u64::<BigEndian>(entry.id.sequence)
                    .context("Failed to write stream entry sequence")?;

                write_length(w, entry.data.len() as u32, version)?;

                for (field, val) in &entry.data {
                    let fb = field.as_bytes();

                    write_length(w, fb.len() as u32, version)?;

                    w.write_all(fb).context("Failed to write stream field")?;

                    write_value_inner(w, val, version)?;
                }
            }
            Ok(())
        }
        Value::Bitmap(bm) => {
            w.write_u8(TAG_BITMAP)
                .context("Failed to write BITMAP tag")?;

            let bytes = bm.as_bytes();

            write_length(w, bytes.len() as u32, version)?;

            w.write_all(bytes).context("Failed to write bitmap data")?;

            Ok(())
        }
    }
}

/// Original `write_dump` (buffers everything in memory), retained for
/// compatibility.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_dump<W: Write>(
    w: &mut W,
    kvs: impl Iterator<Item = (Sds, Value)>,
) -> ZumicResult<()> {
    write_dump_versioned(w, kvs, FormatVersion::current())
}

/// `write_dump` with an explicit format version.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_dump_versioned<W: Write>(
    w: &mut W,
    kvs: impl Iterator<Item = (Sds, Value)>,
    version: FormatVersion,
) -> ZumicResult<()> {
    let mut buf = Vec::new();
    buf.extend_from_slice(FILE_MAGIC);
    buf.push(version as u8);

    let items: Vec<_> = kvs.collect();
    buf.reserve(items.len().saturating_mul(64));

    write_length(&mut buf, items.len() as u32, version)?;

    for (key, val) in items {
        let kb = key.as_bytes();
        write_length(&mut buf, kb.len() as u32, version)?;
        w.write_all(kb).context("Failed to write key")?;
        write_value_inner(&mut buf, &val, version)?;
    }

    let mut hasher = Hasher::new();
    hasher.update(&buf);
    let crc = hasher.finalize();

    w.write_all(&buf).context("Failed to write dump body")?;
    w.write_u32::<BigEndian>(crc)
        .context("Failed to write CRC32")?;
    Ok(())
}

/// Streaming dump writer: does not buffer all items in memory.
///
/// Requires an `ExactSizeIterator` so the element count is known up front.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_dump_streaming<W: Write, I>(
    w: &mut W,
    kvs: I,
) -> ZumicResult<()>
where
    I: ExactSizeIterator<Item = (Sds, Value)>,
{
    write_dump_streaming_versioned(w, kvs, FormatVersion::current())
}

/// Streaming dump writer with an explicit format version.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_dump_streaming_versioned<W: Write, I>(
    w: &mut W,
    kvs: I,
    version: FormatVersion,
) -> ZumicResult<()>
where
    I: ExactSizeIterator<Item = (Sds, Value)>,
{
    let mut hasher = Hasher::new();

    let mut write_and_hash = |bytes: &[u8]| -> ZumicResult<()> {
        w.write_all(bytes).context("Failed to write")?;

        hasher.update(bytes);

        Ok(())
    };

    write_and_hash(FILE_MAGIC).context("Failed to write magic")?;

    let ver_byte = [version as u8];

    write_and_hash(&ver_byte).context("Failed to write version")?;

    let count = kvs.len() as u32;
    let mut cnt_buf = Vec::new();

    write_length(&mut cnt_buf, count, version)?;
    write_and_hash(&cnt_buf).context("Failed to write item count")?;

    for (key, val) in kvs {
        let kb = key.as_bytes();
        let mut tmp = Vec::with_capacity(8 + kb.len());

        write_length(&mut tmp, kb.len() as u32, version)?;

        tmp.extend_from_slice(kb);

        write_value_inner(&mut tmp, &val, version)?;
        write_and_hash(&tmp).context("Failed to write record")?;
    }

    let crc = hasher.finalize();

    w.write_u32::<BigEndian>(crc)
        .context("Failed to write CRC32")?;

    Ok(())
}

/// Writes a stream: a header followed by `[keylen, key, value]` records and an
/// `TAG_EOF` marker.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_stream<W: Write>(
    w: &mut W,
    kvs: impl Iterator<Item = (Sds, Value)>,
) -> ZumicResult<()> {
    write_stream_versioned(w, kvs, FormatVersion::current())
}

/// `write_stream` with an explicit format version.
///
/// # Errors
///
/// Returns an error if a value cannot be serialized or written.
pub fn write_stream_versioned<W: Write>(
    w: &mut W,
    kvs: impl Iterator<Item = (Sds, Value)>,
    version: FormatVersion,
) -> ZumicResult<()> {
    w.write_all(FILE_MAGIC).context("Failed to write magic")?;
    w.write_u8(version as u8)
        .context("Failed to write version")?;

    for (key, val) in kvs {
        let kb = key.as_bytes();

        write_length(w, kb.len() as u32, version)?;

        w.write_all(kb).context("Failed to write key")?;

        write_value_versioned(w, &val, version)?;
    }

    w.write_u8(TAG_EOF).context("Failed to write EOF tag")?;

    Ok(())
}

/// Writes a length: a big-endian `u32` (V1/V2) or a varint (V3).
///
/// # Returns
///
/// The number of bytes written.
///
/// # Errors
///
/// Returns an error if the length prefix cannot be written.
#[inline]
fn write_length<W: Write>(
    w: &mut W,
    len: u32,
    version: FormatVersion,
) -> ZumicResult<usize> {
    if version.uses_varint() {
        varint::write_varint(w, len).context("Failed to write varint length") // V3: 1-5 byte
    } else {
        w.write_u32::<BigEndian>(len)
            .context("Failed to write fixed length")?; // V1/V2: always 4 byte

        Ok(4)
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::{
        database::Bitmap,
        engine::{decompress_block, read_dump, read_value_with_version, StreamReader},
        Sds,
    };

    #[test]
    fn test_write_read_int() {
        let original = Value::Int(-123_456);
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn test_write_read_float() {
        let original = Value::Float(std::f64::consts::PI);
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        match decoded {
            Value::Float(f) => assert!((f - std::f64::consts::PI).abs() < 1e-10),
            _ => panic!("Expected Float"),
        }
    }

    #[test]
    fn test_write_read_bool() {
        let original = Value::Bool(true);
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn test_write_read_null() {
        let original = Value::Null;
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn test_write_read_str() {
        let original = Value::Str(Sds::from_str("hello"));
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn test_should_compress_threshold() {
        assert!(!should_compress(0));
        assert!(!should_compress(63));
        assert!(!should_compress(64 - 1));
        assert!(should_compress(64));
        assert!(should_compress(1000));
    }

    #[test]
    fn test_compress_decompress_roundtrip_small() {
        let data = b"short data";
        // small data: compress_block still works, but write logic won't use it
        let compressed = compress_block(data).expect("compress failed");
        let decompressed = decompress_block(&compressed).expect("decompress failed");

        assert_eq!(&decompressed, data);
    }

    #[test]
    fn test_compress_decompress_roundtrip_large() {
        // generate > MIN_COMPRESSION_SIZE bytes
        let data: Vec<u8> = (0u16..200).map(|i| (i % 256) as u8).collect();

        assert!(should_compress(data.len()));

        let compressed = compress_block(&data).expect("compress failed");

        // compressed buffer must be smaller or at least non-zero
        assert_ne!(compressed, [] as [u8; 0]);

        let decompressed = decompress_block(&compressed).expect("decompress failed");

        assert_eq!(decompressed, data);
    }

    #[test]
    fn test_decompress_invalid_data() {
        // random bytes should error
        let bad = vec![0u8; 10];
        let err = decompress_block(&bad).unwrap_err();

        // error kind is Other (from zstd)
        assert_eq!(err.kind(), std::io::ErrorKind::Other);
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
    fn doc_test_dump_crc_mismatch() {
        let items = vec![(Sds::from_str("key"), Value::Bool(false))];
        let mut buf = Vec::new();

        write_dump(&mut buf, items.into_iter()).unwrap();

        // «Поломаем» последний (CRC) байт
        let last = buf.len() - 1;

        buf[last] ^= 0xFF;

        let err = read_dump(&mut &buf[..]).unwrap_err();
        let err_msg = err.to_string();

        assert!(
            err_msg.contains("CRC") || err_msg.contains("mismatch") || err_msg.contains("checksum"),
            "Expected CRC-related error, got: {err_msg}"
        );
    }

    #[test]
    fn doc_test_dump_empty() {
        let mut buf = Vec::new();

        write_dump(&mut buf, Vec::<(Sds, Value)>::new().into_iter()).unwrap();

        let got = read_dump(&mut &buf[..]).unwrap();

        assert_eq!(got.len(), 0);
    }

    #[test]
    fn doc_test_dump_bad_magic() {
        let mut buf = Vec::new();

        buf.extend(b"BAD"); // неправильная магия
        buf.push(FormatVersion::V1 as u8);
        buf.extend(&0u32.to_be_bytes()); // count = 0
        buf.extend(&0u32.to_be_bytes()); // фиктивный CRC32

        assert!(read_dump(&mut &buf[..]).is_err());
    }

    #[test]
    fn test_write_read_array() {
        let original = Value::Array(vec![Value::Int(42), Value::Str(Sds::from_str("foo"))]);
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        assert_eq!(decoded, original);
    }

    #[test]
    fn test_write_read_bitmap() {
        let mut bm = Bitmap::new();

        bm.bytes = vec![0xAA, 0xBB, 0xCC];

        let original = Value::Bitmap(bm.clone());
        let mut buf = Vec::new();

        write_value(&mut buf, &original).unwrap();

        let mut cursor = Cursor::new(buf);
        let decoded =
            read_value_with_version(&mut cursor, FormatVersion::current(), None, 0).unwrap();

        if let Value::Bitmap(decoded_bm) = decoded {
            assert_eq!(decoded_bm.as_bytes(), &bm.bytes[..]);
        } else {
            panic!("Expected Bitmap");
        }
    }

    #[test]
    fn test_write_stream_eof() {
        let mut buf = Vec::new();

        buf.extend(FILE_MAGIC);
        buf.push(FormatVersion::V1 as u8);
        buf.push(TAG_EOF);

        let mut reader = StreamReader::new(&buf[..]).unwrap();

        assert!(reader.next().is_none());
    }
}
