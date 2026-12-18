//! Core bitmap implementation.

use std::ops::{BitAnd, BitOr, BitXor, Not};

use serde::{Deserialize, Serialize};

use crate::database::{
    bitmap_compressed::CompressedBitmap,
    bitmap_search::{
        find_first_clear_bytes, find_first_set_bytes, find_last_clear_bytes, find_last_set_bytes,
    },
    bitmap_simd::{bitcount_auto, bitcount_with_strategy, BitcountStrategy, CpuFeatures},
    BIT_COUNT_TABLE,
};

/// A dynamically sized bit array supporting bitwise operations and set-bit
/// counting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bitmap {
    /// Backing byte storage; each byte holds eight bits.
    pub bytes: Vec<u8>,

    /// Cached CPU features used to choose the optimal bitcount strategy.
    #[serde(skip)]
    pub strategy: Option<BitcountStrategy>,
}

impl Bitmap {
    /// Creates a new empty `Bitmap`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bytes: Vec::new(),
            strategy: None,
        }
    }

    /// Creates a `Bitmap` sized for `bits` bits, with every bit initialized to
    /// zero.
    #[must_use]
    pub fn with_capacity(bits: usize) -> Self {
        let byte_len = bits.div_ceil(8);
        Self {
            bytes: vec![0u8; byte_len],
            strategy: None,
        }
    }

    /// Sets the bit at `bit_offset` to `value`.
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

    /// Returns the memory held by this instance, excluding allocator overhead.
    #[must_use]
    pub const fn memory_usage(&self) -> usize {
        std::mem::size_of::<Self>() + self.bytes.capacity()
    }

    /// Returns a compressed copy of this bitmap.
    #[must_use]
    pub fn compress(&self) -> CompressedBitmap {
        CompressedBitmap::from(self)
    }

    /// Finds the first set bit in `[start, end)`.
    #[must_use]
    pub fn find_first_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        find_first_set_bytes(&self.bytes, start, end)
    }

    /// Finds the first clear bit in `[start, end)`.
    #[must_use]
    pub fn find_first_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        find_first_clear_bytes(&self.bytes, start, end)
    }

    /// Finds the last set bit in `[start, end)`.
    #[must_use]
    pub fn find_last_set(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        find_last_set_bytes(&self.bytes, start, end)
    }

    /// Finds the last clear bit in `[start, end)`.
    #[must_use]
    pub fn find_last_clear(
        &self,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        find_last_clear_bytes(&self.bytes, start, end)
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

    #[test]
    fn test_bit_order_is_msb_first() {
        let mut bitmap = Bitmap::new();

        bitmap.set_bit(0, true);

        assert_eq!(bitmap.as_bytes(), &[0b1000_0000]);

        bitmap.set_bit(7, true);

        assert_eq!(bitmap.as_bytes(), &[0b1000_0001]);

        bitmap.set_bit(8, true);

        assert_eq!(bitmap.as_bytes(), &[0b1000_0001, 0b1000_0000]);
        assert!(bitmap.get_bit(0));
        assert!(!bitmap.get_bit(1));
        assert!(bitmap.get_bit(7));
        assert!(bitmap.get_bit(8));
        assert!(!bitmap.get_bit(9));
    }

    #[test]
    fn test_growth_and_length() {
        let mut bitmap = Bitmap::new();

        assert_eq!(bitmap.bit_len(), 0);
        assert_eq!(bitmap.as_bytes(), &[] as &[u8]);
        assert!(!bitmap.get_bit(0));
        // clearing a bit past the end still grows the buffer
        assert!(!bitmap.set_bit(100, false));
        assert_eq!(bitmap.bit_len(), 104);
        assert_eq!(bitmap.as_bytes().len(), 13);
        assert!(bitmap.as_bytes().iter().all(|&b| b == 0));
        assert!(!bitmap.set_bit(100, true));
        assert_eq!(bitmap.bit_len(), 104);
        assert!(bitmap.get_bit(100));
        assert!(!bitmap.get_bit(101));
        assert!(bitmap.set_bit(100, false));
        assert_eq!(bitmap.bit_len(), 104);
    }

    #[test]
    fn test_with_capacity_rounds_to_bytes() {
        let bitmap = Bitmap::with_capacity(0);

        assert_eq!(bitmap.bit_len(), 0);
        assert_eq!(bitmap.as_bytes(), &[] as &[u8]);

        let bitmap = Bitmap::with_capacity(1);

        assert_eq!(bitmap.bit_len(), 8);
        assert_eq!(bitmap.as_bytes(), &[0]);

        let bitmap = Bitmap::with_capacity(9);

        assert_eq!(bitmap.bit_len(), 16);
        assert_eq!(bitmap.as_bytes().len(), 2);

        let bitmap = Bitmap::with_capacity(64);

        assert_eq!(bitmap.bit_len(), 64);
        assert!(bitmap.as_bytes().iter().all(|&b| b == 0));
    }

    #[test]
    fn test_bitcount_edges() {
        let mut bitmap = Bitmap::with_capacity(64);

        for bit in [0usize, 7, 8, 15, 31, 63] {
            bitmap.set_bit(bit, true);
        }

        // empty and inverted ranges
        assert_eq!(bitmap.bitcount(0, 0), 0);
        assert_eq!(bitmap.bitcount(10, 10), 0);
        assert_eq!(bitmap.bitcount(40, 10), 0);
        assert_eq!(bitmap.bitcount(100, 200), 0);
        // end clamps to the bitmap length
        assert_eq!(bitmap.bitcount(0, 10_000), 6);
        // byte-aligned windows (end % 8 == 0)
        assert_eq!(bitmap.bitcount(0, 8), 2);
        assert_eq!(bitmap.bitcount(8, 16), 2);
        assert_eq!(bitmap.bitcount(16, 24), 0);
        // unaligned windows crossing byte boundaries
        assert_eq!(bitmap.bitcount(7, 9), 2);
        assert_eq!(bitmap.bitcount(1, 7), 0);
        assert_eq!(bitmap.bitcount(6, 8), 1);
        assert_eq!(bitmap.bitcount(31, 32), 1);
        assert_eq!(bitmap.bitcount(0, 64), 6);
    }

    #[test]
    fn test_bitcount_all_and_strategies() {
        let mut bitmap = Bitmap::new();

        for bit in [0usize, 1, 9, 63, 64, 300] {
            bitmap.set_bit(bit, true);
        }

        assert_eq!(bitmap.bitcount_all(), 6);
        assert_eq!(bitmap.bitcount_all(), bitmap.bitcount(0, bitmap.bit_len()));

        for strategy in [
            BitcountStrategy::LookupTable,
            BitcountStrategy::Popcnt,
            BitcountStrategy::Avx2,
        ] {
            assert_eq!(
                bitmap.bitcount_with_strategy(0, bitmap.bit_len(), strategy),
                6
            );
            assert_eq!(bitmap.bitcount_with_strategy(9, 65, strategy), 3);
            assert_eq!(bitmap.bitcount_with_strategy(10, 10, strategy), 0);
            assert_eq!(bitmap.bitcount_with_strategy(0, 0, strategy), 0);
        }
    }

    #[test]
    fn test_bitop_lengths_and_empty_operands() {
        let mut a = Bitmap::new();
        let mut b = Bitmap::new();

        a.set_bit(3, true);
        a.set_bit(40, true);
        b.set_bit(3, true);
        b.set_bit(100, true);

        let and = &a & &b;
        let or = &a | &b;
        let xor = &a ^ &b;

        // AND truncates to the shorter operand
        assert_eq!(and.bit_len(), a.bit_len().min(b.bit_len()));
        assert_eq!(and.as_bytes(), &[0b0001_0000, 0, 0, 0, 0, 0]);
        assert_eq!(or.bit_len(), a.bit_len().max(b.bit_len()));
        assert_eq!(xor.bit_len(), or.bit_len());
        assert_eq!(and.bitcount_all(), 1);
        assert_eq!(or.bitcount_all(), 3);
        assert_eq!(xor.bitcount_all(), 2);

        // empty operands behave like zero padding
        let empty = Bitmap::new();

        assert_eq!((&empty & &a).as_bytes(), &[] as &[u8]);
        assert_eq!((&a & &empty).as_bytes(), &[] as &[u8]);
        assert_eq!((&empty | &a).as_bytes(), a.as_bytes());
        assert_eq!((&empty ^ &a).as_bytes(), a.as_bytes());
    }

    #[test]
    fn test_not_full_inversion_and_length() {
        let mut bitmap = Bitmap::with_capacity(16);

        bitmap.set_bit(0, true);
        bitmap.set_bit(15, true);

        let not = !&bitmap;

        assert_eq!(not.bit_len(), bitmap.bit_len());
        assert_eq!(not.as_bytes(), &[0b0111_1111, 0b1111_1110]);
        assert_eq!((!&not).as_bytes(), bitmap.as_bytes());

        let default = Bitmap::default();

        assert_eq!(default.bit_len(), 0);
        assert_eq!(default.as_bytes(), &[] as &[u8]);
    }

    #[test]
    fn test_memory_usage_dense() {
        let empty = Bitmap::new();

        assert_eq!(empty.memory_usage(), std::mem::size_of::<Bitmap>());

        let mut bitmap = Bitmap::with_capacity(1024);

        assert_eq!(
            bitmap.memory_usage(),
            std::mem::size_of::<Bitmap>() + bitmap.as_bytes().len()
        );
        assert!(bitmap.memory_usage() >= std::mem::size_of::<Bitmap>() + 128);

        bitmap.set_bit(5000, true);

        assert!(bitmap.memory_usage() >= std::mem::size_of::<Bitmap>() + bitmap.as_bytes().len());
        assert!(bitmap.memory_usage() > empty.memory_usage());
    }

    #[test]
    fn test_find_first_set() {
        let mut bitmap = Bitmap::with_capacity(16);

        // empty bitmap -> no set bits
        assert_eq!(bitmap.find_first_set(0, 16), None);
        assert_eq!(bitmap.find_first_set(0, 0), None);
        assert_eq!(bitmap.find_first_set(5, 5), None);

        bitmap.set_bit(2, true);
        bitmap.set_bit(4, true);
        bitmap.set_bit(15, true);

        assert_eq!(bitmap.find_first_set(0, 16), Some(2));
        assert_eq!(bitmap.find_first_set(2, 16), Some(2));
        assert_eq!(bitmap.find_first_set(3, 16), Some(4));
        assert_eq!(bitmap.find_first_set(5, 16), Some(15));
        assert_eq!(bitmap.find_first_set(5, 15), None); // end is exclusive
        assert_eq!(bitmap.find_first_set(16, 32), None); // start beyond len
    }

    #[test]
    fn test_find_first_clear() {
        let mut bitmap = Bitmap::with_capacity(16);

        // all clear
        assert_eq!(bitmap.find_first_clear(0, 16), Some(0));

        // set all bits in range
        for bit in 0..16 {
            bitmap.set_bit(bit, true);
        }
        assert_eq!(bitmap.find_first_clear(0, 16), None);

        bitmap.set_bit(5, false);
        bitmap.set_bit(10, false);

        assert_eq!(bitmap.find_first_clear(0, 16), Some(5));
        assert_eq!(bitmap.find_first_clear(6, 16), Some(10));
        assert_eq!(bitmap.find_first_clear(0, 5), None); // end is exclusive
    }

    #[test]
    fn test_find_last_set() {
        let mut bitmap = Bitmap::with_capacity(16);

        assert_eq!(bitmap.find_last_set(0, 16), None);

        bitmap.set_bit(2, true);
        bitmap.set_bit(4, true);
        bitmap.set_bit(15, true);

        assert_eq!(bitmap.find_last_set(0, 16), Some(15));
        assert_eq!(bitmap.find_last_set(0, 15), Some(4)); // end is exclusive
        assert_eq!(bitmap.find_last_set(0, 5), Some(4));
        assert_eq!(bitmap.find_last_set(0, 4), Some(2));
        assert_eq!(bitmap.find_last_set(0, 2), None);
        assert_eq!(bitmap.find_last_set(16, 32), None);
    }

    #[test]
    fn test_find_last_clear() {
        let mut bitmap = Bitmap::with_capacity(16);

        // all clear -> last clear is end-1
        assert_eq!(bitmap.find_last_clear(0, 16), Some(15));

        for bit in 0..16 {
            bitmap.set_bit(bit, true);
        }
        assert_eq!(bitmap.find_last_clear(0, 16), None);

        bitmap.set_bit(3, false);
        bitmap.set_bit(12, false);

        assert_eq!(bitmap.find_last_clear(0, 16), Some(12));
        assert_eq!(bitmap.find_last_clear(0, 12), Some(3)); // end is exclusive
        assert_eq!(bitmap.find_last_clear(4, 12), None);
    }
}
