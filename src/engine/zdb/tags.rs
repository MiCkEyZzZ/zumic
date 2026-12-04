//! Tag bytes for the ZDB binary format.
//!
//! Each [`crate::Value`] variant is prefixed with one of these single-byte
//! tags so the decoder can distinguish payload types.

/// String (`Sds`).
pub const TAG_STR: u8 = 0x01;

/// Signed 64-bit integer (`i64`).
pub const TAG_INT: u8 = 0x02;

/// 64-bit floating-point number (`f64`).
pub const TAG_FLOAT: u8 = 0x03;

/// Boolean value (`bool`).
pub const TAG_BOOL: u8 = 0x0B;

/// Null value.
pub const TAG_NULL: u8 = 0x04;

/// List of strings.
pub const TAG_LIST: u8 = 0x05;

/// Hash table (`map<Sds, Sds>`).
pub const TAG_HASH: u8 = 0x06;

/// Sorted set (`ZSet`).
pub const TAG_ZSET: u8 = 0x07;

/// Set (`Set<Sds>`).
pub const TAG_SET: u8 = 0x08;

/// `HyperLogLog`.
pub const TAG_HLL: u8 = 0x09;

/// Stream.
pub const TAG_SSTREAM: u8 = 0x0A;

/// Compressed data block (Zstd).
pub const TAG_COMPRESSED: u8 = 0x0C;

/// End-of-stream (`EOF`) marker in the streaming dump format.
pub const TAG_EOF: u8 = 0xFF;

/// Array of arbitrary values (`Value::Array`).
pub const TAG_ARRAY: u8 = 0x0D;

/// Bitmap (`Value::Bitmap`).
pub const TAG_BITMAP: u8 = 0x0E;
