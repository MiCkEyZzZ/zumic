//! Block compression helpers for the ZDB format.
//!
//! Provides the compression threshold check and Zstandard (Zstd) block
//! compression and decompression wrappers.

use std::io;

use zstd::stream::{decode_all, encode_all};

/// The minimum input size, in bytes, for which compression should be attempted.
const MIN_COMPRESSION_SIZE: usize = 64;

/// Determines whether a data block meets the minimum size threshold for
/// compression.
#[must_use]
pub const fn should_compress(size: usize) -> bool {
    size >= MIN_COMPRESSION_SIZE
}

/// Compresses a byte slice using the Zstandard (Zstd) algorithm.
///
/// # Errors
///
/// - I/O error if the Zstd encoder fails to compress the input.
pub fn compress_block(data: &[u8]) -> io::Result<Vec<u8>> {
    // Compression level: 3 balances speed and size.
    encode_all(data, 3)
}

/// Decompresses a block of data encoded with Zstandard (Zstd).
///
/// # Errors
///
/// - I/O error if the input is not a valid Zstd stream or decompression
///   otherwise fails.
pub fn decompress_block(data: &[u8]) -> io::Result<Vec<u8>> {
    decode_all(data)
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_should_compress_threshold() {
        // Ниже порога
        assert!(!should_compress(0));
        assert!(!should_compress(MIN_COMPRESSION_SIZE - 1));
        // На пороге и выше
        assert!(should_compress(MIN_COMPRESSION_SIZE));
        assert!(should_compress(MIN_COMPRESSION_SIZE + 1));
    }

    #[test]
    fn test_compress_decompress_roundtrip_small() {
        let data = b"short data";
        // даже если мы не будем использовать compress_block при write, сама библиотека
        // работает
        let compressed = compress_block(data).expect("compress failed");
        let decompressed = decompress_block(&compressed).expect("decompress failed");

        assert_eq!(&decompressed, data);
    }

    #[test]
    fn test_compress_decompress_roundtrip_large() {
        // создаём буфер > MIN_COMPRESSION_SIZE
        let data: Vec<u8> = (0..(MIN_COMPRESSION_SIZE * 2))
            .map(|i| (i % 256) as u8)
            .collect();

        assert!(should_compress(data.len()));

        let compressed = compress_block(&data).expect("compress failed");

        // Убедимся, что что-то действительно сжалось
        assert_ne!(compressed, [] as [u8; 0]);

        let decompressed = decompress_block(&compressed).expect("decompress failed");

        assert_eq!(decompressed, data);
    }

    #[test]
    fn test_decompress_invalid_data() {
        // Некорректные данные приводят к ошибке
        let bad = vec![0u8; 10];
        let err = decompress_block(&bad).unwrap_err();

        assert_eq!(err.kind(), std::io::ErrorKind::Other);
    }
}
