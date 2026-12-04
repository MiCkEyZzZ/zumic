//! Core bitmap implementation.
//!
//! Provides the [`Bitmap`] type for storing and manipulating bit arrays with:
//! - setting and reading individual bits by offset,
//! - counting set bits over a range (with SIMD acceleration when available),
//! - bitwise logical operations (`AND`, `OR`, `XOR`, `NOT`) between bitmaps.
//!
//! Used, for example, by the `SETBIT`, `GETBIT`, `BITCOUNT`, and `BITOP`
//! commands.

use std::ops::{BitAnd, BitOr, BitXor, Not};

use serde::{Deserialize, Serialize};

use crate::database::{
    bitmap_simd::{bitcount_auto, bitcount_with_strategy, BitcountStrategy, CpuFeatures},
    BIT_COUNT_TABLE,
};

/// A dynamically sized bit array supporting bitwise operations and set-bit
/// counting.
///
/// Bit offsets follow the Redis convention: offset `0` addresses the most
/// significant bit of the first byte. The backing buffer grows automatically
/// when a bit beyond the current length is set. Set-bit counting picks the best
/// available strategy (AVX2, POPCNT, or a lookup table) at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bitmap {
    /// Backing byte storage; each byte holds eight bits.
    pub bytes: Vec<u8>,

    /// Cached CPU features used to choose the optimal bitcount strategy.
    ///
    /// Skips serialization and is recomputed when needed.
    #[serde(skip)]
    pub strategy: Option<BitcountStrategy>,
}

impl Bitmap {
    /// Creates a new empty `Bitmap`.
    ///
    /// The backing buffer grows automatically when bits are set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            strategy: None,
        }
    }

    /// Creates a `Bitmap` sized for `bits` bits, with every bit initialized to
    /// zero.
    ///
    /// # Arguments
    /// * `bits` — number of bits to reserve space for.
    #[must_use]
    pub fn with_capacity(bits: usize) -> Self {
        let byte_len = bits.div_ceil(8);
        Self {
            bytes: vec![0u8; byte_len],
            strategy: None,
        }
    }

    /// Sets the bit at `bit_offset` to `value`.
    ///
    /// The backing buffer grows automatically when the offset is beyond the
    /// current length.
    ///
    /// # Returns
    /// `true` if the bit was previously set, otherwise `false`.
    pub fn set_bit(
        &mut self,
        bit_offset: usize,
        value: bool,
    ) -> bool {
        let byte_index = bit_offset / 8;
        let bit_index = bit_offset % 8;

        if byte_index >= self.bytes.len() {
            self.bytes.resize(byte_index + 1, 0);
        }

        let byte = &mut self.bytes[byte_index];
        let mask = 1 << (7 - bit_index);
        let old = *byte & mask != 0;

        if value {
            *byte |= mask;
        } else {
            *byte &= !mask;
        }

        old
    }

    /// Returns the value of the bit at `bit_offset`.
    ///
    /// Returns `false` if the offset is outside the current length.
    #[must_use]
    pub fn get_bit(
        &self,
        bit_offset: usize,
    ) -> bool {
        let byte_index = bit_offset / 8;
        let bit_index = bit_offset % 8;

        if byte_index >= self.bytes.len() {
            return false;
        }

        let byte = self.bytes[byte_index];
        (byte >> (7 - bit_index)) & 1 == 1
    }

    /// Counts the set (`true`) bits in the half-open range `[start, end)`.
    ///
    /// Uses SIMD instructions (AVX2, POPCNT) when available, automatically
    /// selecting the optimal implementation.
    #[must_use]
    pub fn bitcount(
        &self,
        start: usize,
        end: usize,
    ) -> usize {
        let end = end.min(self.bit_len());
        let start = start.min(end);
        if start >= end {
            return 0;
        }

        let start_byte = start / 8;
        let end_byte = (end - 1) / 8;

        if start_byte == end_byte {
            let sb = start % 8;
            let eb = end % 8;
            let mask = if eb == 0 {
                0xFFu8 >> sb
            } else {
                (0xFFu8 >> sb) & (0xFFu8 << (8 - eb))
            };
            return BIT_COUNT_TABLE[(self.bytes[start_byte] & mask) as usize] as usize;
        }

        let sb = start % 8;
        let first_mask = 0xFFu8 >> sb;
        let mut count = BIT_COUNT_TABLE[(self.bytes[start_byte] & first_mask) as usize] as usize;

        if end_byte > start_byte + 1 {
            let middle_bytes = &self.bytes[start_byte + 1..end_byte];
            count += bitcount_auto(middle_bytes);
        }

        let eb = end % 8;
        let last_mask = if eb == 0 { 0xFFu8 } else { 0xFFu8 << (8 - eb) };
        count + BIT_COUNT_TABLE[(self.bytes[end_byte] & last_mask) as usize] as usize
    }

    /// Counts every set bit in the bitmap using SIMD acceleration.
    #[must_use]
    pub fn bitcount_all(&self) -> usize {
        bitcount_auto(&self.bytes)
    }

    /// Counts the set bits in the half-open range `[start, end)` using an
    /// explicit strategy.
    ///
    /// Unlike [`bitcount`](Self::bitcount), this does not auto-detect the CPU;
    /// the caller chooses how the middle bytes are counted.
    #[must_use]
    pub fn bitcount_with_strategy(
        &self,
        start: usize,
        end: usize,
        strategy: BitcountStrategy,
    ) -> usize {
        let end = end.min(self.bit_len());
        let start = start.min(end);
        if start >= end {
            return 0;
        }

        let start_byte = start / 8;
        let end_byte = (end - 1) / 8;

        if start_byte == end_byte {
            let sb = start % 8;
            let eb = end % 8;
            let mask = if eb == 0 {
                0xFFu8 >> sb
            } else {
                (0xFFu8 >> sb) & (0xFFu8 << (8 - eb))
            };
            return BIT_COUNT_TABLE[(self.bytes[start_byte] & mask) as usize] as usize;
        }

        let sb = start % 8;
        let first_mask = 0xFFu8 >> sb;
        let mut count = BIT_COUNT_TABLE[(self.bytes[start_byte] & first_mask) as usize] as usize;

        if end_byte > start_byte + 1 {
            let middle_bytes = &self.bytes[start_byte + 1..end_byte];
            count += bitcount_with_strategy(middle_bytes, strategy);
        }

        let eb = end % 8;
        let last_mask = if eb == 0 { 0xFFu8 } else { 0xFFu8 << (8 - eb) };
        count + BIT_COUNT_TABLE[(self.bytes[end_byte] & last_mask) as usize] as usize
    }

    /// Returns the length of the bitmap in bits (always a multiple of 8).
    #[must_use]
    pub const fn bit_len(&self) -> usize {
        self.bytes.len() * 8
    }

    /// Returns a shared reference to the underlying byte buffer (`&[u8]`).
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Detects the CPU features available on the current machine.
    #[must_use]
    pub fn cpu_features() -> CpuFeatures {
        CpuFeatures::detect()
    }

    /// Returns the optimal bitcount strategy for the current CPU.
    #[must_use]
    pub fn best_strategy() -> BitcountStrategy {
        Self::cpu_features().best_strategy()
    }
}

impl BitAnd for &Bitmap {
    /// A new bitmap containing the bitwise AND of the operands.
    type Output = Bitmap;

    /// Computes the bitwise AND, truncating to the shorter operand.
    fn bitand(
        self,
        rhs: Self,
    ) -> Self::Output {
        Bitmap {
            bytes: self
                .bytes
                .iter()
                .zip(rhs.bytes.iter())
                .map(|(a, b)| a & b)
                .collect(),
            strategy: None,
        }
    }
}

impl BitOr for &Bitmap {
    /// A new bitmap containing the bitwise OR of the operands.
    type Output = Bitmap;

    /// Computes the bitwise OR, padding the shorter operand with zero bytes.
    fn bitor(
        self,
        rhs: Self,
    ) -> Self::Output {
        let len = self.bytes.len().max(rhs.bytes.len());
        let mut result = Vec::with_capacity(len);
        for i in 0..len {
            let a = self.bytes.get(i).copied().unwrap_or(0);
            let b = rhs.bytes.get(i).copied().unwrap_or(0);
            result.push(a | b);
        }
        Bitmap {
            bytes: result,
            strategy: None,
        }
    }
}

impl BitXor for &Bitmap {
    /// A new bitmap containing the bitwise XOR of the operands.
    type Output = Bitmap;

    /// Computes the bitwise XOR, padding the shorter operand with zero bytes.
    fn bitxor(
        self,
        rhs: Self,
    ) -> Self::Output {
        let len = self.bytes.len().max(rhs.bytes.len());
        let mut result = Vec::with_capacity(len);
        for i in 0..len {
            let a = self.bytes.get(i).copied().unwrap_or(0);
            let b = rhs.bytes.get(i).copied().unwrap_or(0);
            result.push(a ^ b);
        }
        Bitmap {
            bytes: result,
            strategy: None,
        }
    }
}

impl Not for &Bitmap {
    /// A new bitmap containing the bitwise NOT of the operand.
    type Output = Bitmap;

    /// Computes the bitwise NOT, inverting every bit of every byte.
    fn not(self) -> Self::Output {
        Bitmap {
            bytes: self.bytes.iter().map(|b| !b).collect(),
            strategy: None,
        }
    }
}

impl Default for Bitmap {
    /// Creates an empty bitmap.
    fn default() -> Self {
        Self::new()
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_set_get_bit() {
        let mut bitmap = Bitmap::new();

        assert!(!bitmap.set_bit(5, true));
        assert!(bitmap.get_bit(5));
        assert!(bitmap.set_bit(5, false));
        assert!(!bitmap.get_bit(5));
    }

    #[test]
    fn test_bitcount() {
        let mut bitmap = Bitmap::new();

        bitmap.set_bit(0, true);
        bitmap.set_bit(3, true);
        bitmap.set_bit(15, true);

        assert_eq!(bitmap.bitcount(0, 16), 3);
        assert_eq!(bitmap.bitcount(4, 15), 0);
    }

    #[test]
    fn test_bitop_and_or_xor() {
        let mut a = Bitmap::new();
        let mut b = Bitmap::new();

        a.set_bit(1, true);
        a.set_bit(3, true);
        b.set_bit(3, true);
        b.set_bit(4, true);

        let and = &a & &b;
        let or = &a | &b;
        let xor = &a ^ &b;

        assert!(and.get_bit(3));
        assert!(!and.get_bit(1));
        assert!(or.get_bit(1));
        assert!(or.get_bit(4));
        assert!(xor.get_bit(1));
        assert!(!xor.get_bit(3));
        assert!(xor.get_bit(4));
    }

    #[test]
    fn test_bitop_not() {
        let mut bitmap = Bitmap::with_capacity(8);

        bitmap.set_bit(1, true);
        bitmap.set_bit(7, true);

        let not = &bitmap.not();

        assert!(!not.get_bit(1));
        assert!(not.get_bit(0));
        assert!(!not.get_bit(7));
    }

    #[test]
    fn test_cpu_features() {
        let features = Bitmap::cpu_features();
        let strategy = Bitmap::best_strategy();

        println!("Detected CPU features: {features:?}");
        println!("Best strategy: {strategy:?}");

        // There should be at least the baseline strategy.
        assert!(matches!(
            strategy,
            BitcountStrategy::LookupTable | BitcountStrategy::Popcnt | BitcountStrategy::Avx2
        ));
    }
}
