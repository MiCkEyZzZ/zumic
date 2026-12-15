//! SIMD-accelerated population count (popcount) for bitmaps.
//!
//! Exposes runtime CPU feature detection through [`CpuFeatures`] and several
//! bitcount strategies through [`BitcountStrategy`]. The public functions are
//! safe wrappers that fall back to a portable lookup-table implementation when
//! the required CPU features are unavailable.

use crate::database::BIT_COUNT_TABLE;

/// Strategy used to count the number of set bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitcountStrategy {
    /// Byte lookup table, which is available on all supported platforms.
    LookupTable,

    /// The `POPCNT` instruction on `x86_64` processors that support the
    /// feature.
    Popcnt,

    /// AVX2 SIMD instructions operating on 256-bit vectors.
    Avx2,
}

/// CPU capabilities relevant to bitcount optimization.
#[derive(Debug, Clone, Copy)]
pub struct CpuFeatures {
    /// Whether the CPU supports the `POPCNT` instruction.
    pub has_popcnt: bool,

    /// Whether the CPU supports AVX2 instructions.
    pub has_avx2: bool,
}

impl CpuFeatures {
    /// Detects the available CPU capabilities at runtime.
    ///
    /// On non-x86_64 targets, both feature flags are set to `false`.
    #[must_use]
    pub fn detect() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            Self {
                has_popcnt: is_x86_feature_detected!("popcnt"),
                has_avx2: is_x86_feature_detected!("avx2"),
            }
        }

        #[cfg(not(target_arch = "x86_64"))]
        {
            Self {
                has_popcnt: false,
                has_avx2: false,
            }
        }
    }

    /// Returns the most suitable bitcount strategy supported by the CPU.
    ///
    /// AVX2 is preferred over `POPCNT`, with the lookup table used as the
    /// portable fallback.
    #[allow(clippy::trivially_copy_pass_by_ref)]
    #[must_use]
    pub const fn best_strategy(&self) -> BitcountStrategy {
        if self.has_avx2 {
            BitcountStrategy::Avx2
        } else if self.has_popcnt {
            BitcountStrategy::Popcnt
        } else {
            BitcountStrategy::LookupTable
        }
    }
}

/// Counts the number of set bits using a byte lookup table.
///
/// Each byte is mapped to its population count through
/// [`BIT_COUNT_TABLE`].
#[must_use]
#[inline]
pub fn bitcount_lookup_table(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .map(|&b| BIT_COUNT_TABLE[b as usize] as usize)
        .sum()
}

/// Counts set bits using the `POPCNT` instruction when available.
///
/// Falls back to the lookup-table implementation if the CPU does not support
/// `POPCNT` or the target architecture is not `x86_64`.
#[must_use]
#[inline]
pub fn bitcount_popcnt(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("popcnt") {
            // SAFETY: Runtime feature detection confirms that the CPU supports
            // POPCNT before calling the target-feature-specific implementation.
            unsafe { bitcount_popcnt_impl(bytes) }
        } else {
            bitcount_lookup_table(bytes)
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        bitcount_lookup_table(bytes)
    }
}

/// Counts set bits using AVX2 SIMD instructions when available.
///
/// Falls back to [`bitcount_popcnt`] when AVX2 is unavailable. The POPCNT
/// wrapper provides a further fallback to the lookup-table implementation.
#[must_use]
pub fn bitcount_avx2(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: Runtime feature detection confirms that the CPU supports
            // AVX2 before calling the target-feature-specific implementation.
            unsafe { bitcount_avx2_impl(bytes) }
        } else {
            bitcount_popcnt(bytes)
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        bitcount_lookup_table(bytes)
    }
}

/// Automatically selects the most efficient available bitcount implementation.
///
/// On `x86_64`, AVX2 is preferred, followed by `POPCNT` and the lookup table.
/// Other architectures use the portable lookup-table implementation.
#[must_use]
#[inline]
pub fn bitcount_auto(bytes: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            bitcount_avx2(bytes)
        } else if is_x86_feature_detected!("popcnt") {
            bitcount_popcnt(bytes)
        } else {
            bitcount_lookup_table(bytes)
        }
    }

    #[cfg(not(target_arch = "x86_64"))]
    {
        bitcount_lookup_table(bytes)
    }
}

/// Counts set bits using the explicitly selected strategy.
///
/// The selected implementation retains its normal runtime feature checks and
/// falls back to a supported implementation when necessary.
#[must_use]
pub fn bitcount_with_strategy(
    bytes: &[u8],
    strategy: BitcountStrategy,
) -> usize {
    match strategy {
        BitcountStrategy::LookupTable => bitcount_lookup_table(bytes),
        BitcountStrategy::Popcnt => bitcount_popcnt(bytes),
        BitcountStrategy::Avx2 => bitcount_avx2(bytes),
    }
}

/// Counts set bits using the `POPCNT` instruction on `x86_64`.
///
/// Processes the input in 64-bit blocks and handles any remaining bytes
/// through the lookup table.
///
/// # Safety
///
/// The caller must ensure that the current CPU supports the `POPCNT` feature.
/// Calling this function without that feature is undefined behavior.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "popcnt")]
unsafe fn bitcount_popcnt_impl(bytes: &[u8]) -> usize {
    // Process eight bytes (u64) at a time using the hardware population count.
    let mut count: usize = 0;
    let mut i = 0usize;
    let len = bytes.len();

    // Walk over u64-sized blocks.
    while i + 8 <= len {
        let mut chunk_bytes = [0u8; 8];

        // Copying into a local array avoids alignment requirements.
        chunk_bytes.copy_from_slice(&bytes[i..i + 8]);

        let v = u64::from_le_bytes(chunk_bytes);

        count += v.count_ones() as usize;

        i += 8;
    }

    // Count any remaining bytes using the lookup table.
    while i < len {
        count += BIT_COUNT_TABLE[bytes[i] as usize] as usize;
        i += 1;
    }

    count
}

/// Counts set bits using AVX2 SIMD instructions on `x86_64`.
///
/// Processes 32 bytes per iteration using nibble-based lookup tables and
/// accumulates the results with vector instructions. Remaining 8-byte blocks
/// are processed with the portable `count_ones` operation, and trailing bytes
/// are handled through the lookup table.
///
/// # Safety
///
/// The caller must ensure that the current CPU supports the AVX2 feature.
/// Calling this function without that feature is undefined behavior.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bitcount_avx2_impl(bytes: &[u8]) -> usize {
    use std::{
        arch::x86_64::{_mm256_set1_epi8, _mm256_setr_epi8},
        convert::TryFrom,
    };

    let mut count = 0usize;
    let mut offset = 0usize;
    let len = bytes.len();

    // Lookup table for the population count of each 4-bit nibble.
    let lookup = _mm256_setr_epi8(
        0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3, 3, 4, 0, 1, 1, 2, 1, 2, 2, 3, 1, 2, 2, 3, 2, 3,
        3, 4,
    );
    let low_mask = _mm256_set1_epi8(0x0f);

    // Process 32 bytes per iteration.
    while len - offset >= 32 {
        use std::arch::x86_64::{
            __m256i, _mm256_add_epi8, _mm256_and_si256, _mm256_extracti128_si256,
            _mm256_loadu_si256, _mm256_sad_epu8, _mm256_setzero_si256, _mm256_shuffle_epi8,
            _mm256_srli_epi16, _mm_extract_epi64,
        };

        let ptr = bytes[offset..].as_ptr();
        // SAFETY: The loop condition guarantees that at least 32 bytes remain.
        // `_mm256_loadu_si256` explicitly supports unaligned memory addresses.
        #[allow(clippy::cast_ptr_alignment)]
        let vec = unsafe { _mm256_loadu_si256(ptr.cast::<__m256i>()) };
        // Split each byte into its low and high nibbles.
        let lo = _mm256_and_si256(vec, low_mask);
        let hi = _mm256_and_si256(_mm256_srli_epi16(vec, 4), low_mask);
        // Count the set bits in each nibble using the lookup table.
        let popcnt_lo = _mm256_shuffle_epi8(lookup, lo);
        let popcnt_hi = _mm256_shuffle_epi8(lookup, hi);
        // Combine the low- and high-nibble counts.
        let sum = _mm256_add_epi8(popcnt_lo, popcnt_hi);
        // Sum the byte counts into 64-bit lanes.
        let sad = _mm256_sad_epu8(sum, _mm256_setzero_si256());
        // Extract and accumulate the population counts from each lane.
        let lower = _mm256_extracti128_si256(sad, 0);
        let upper = _mm256_extracti128_si256(sad, 1);

        // Each extracted value is a non-negative sum of byte population counts.
        count += usize::try_from(_mm_extract_epi64(lower, 0))
            .expect("AVX2 population count must be non-negative");
        count += usize::try_from(_mm_extract_epi64(lower, 1))
            .expect("AVX2 population count must be non-negative");
        count += usize::try_from(_mm_extract_epi64(upper, 0))
            .expect("AVX2 population count must be non-negative");
        count += usize::try_from(_mm_extract_epi64(upper, 1))
            .expect("AVX2 population count must be non-negative");

        offset += 32;
    }

    // Process remaining 8-byte blocks without assuming POPCNT is available.
    while len - offset >= 8 {
        let mut chunk_bytes = [0u8; 8];

        chunk_bytes.copy_from_slice(&bytes[offset..offset + 8]);

        let chunk = u64::from_ne_bytes(chunk_bytes);

        count += chunk.count_ones() as usize;
        offset += 8;
    }

    // Count any remaining bytes using the lookup table.
    for &byte in &bytes[offset..] {
        count += BIT_COUNT_TABLE[byte as usize] as usize;
    }

    count
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference population count used as the oracle for all strategies.
    fn reference(bytes: &[u8]) -> usize {
        bytes.iter().map(|&b| b.count_ones() as usize).sum()
    }

    /// Builds deterministic test data for the selected pattern.
    fn pattern_data(
        pattern: usize,
        len: usize,
    ) -> Vec<u8> {
        let mut state = 0x9E37_79B9_7F4A_7C15u64 ^ (len as u64);
        (0..len)
            .map(|i| match pattern {
                0 => 0x00,
                1 => 0xFF,
                2 => {
                    if i % 2 == 0 {
                        0xAA
                    } else {
                        0x55
                    }
                }
                _ => {
                    state = state
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    (state >> 33) as u8
                }
            })
            .collect()
    }

    const STRATEGIES: [BitcountStrategy; 3] = [
        BitcountStrategy::LookupTable,
        BitcountStrategy::Popcnt,
        BitcountStrategy::Avx2,
    ];

    #[test]
    fn test_cpu_features() {
        let features = CpuFeatures::detect();

        println!("CPU Features: {features:?}");
        println!("Best strategy: {:?}", features.best_strategy());

        // Every supported platform has access to the lookup-table strategy.
        assert!(matches!(
            features.best_strategy(),
            BitcountStrategy::LookupTable | BitcountStrategy::Popcnt | BitcountStrategy::Avx2
        ));
    }

    #[test]
    fn test_strategies_match_reference_across_lengths() {
        for len in 0..=80usize {
            for pattern in 0..4 {
                let bytes = pattern_data(pattern, len);
                let expected = reference(&bytes);

                assert_eq!(
                    bitcount_lookup_table(&bytes),
                    expected,
                    "lookup len={len} pattern={pattern}"
                );
                assert_eq!(
                    bitcount_popcnt(&bytes),
                    expected,
                    "popcnt len={len} pattern={pattern}"
                );
                assert_eq!(
                    bitcount_avx2(&bytes),
                    expected,
                    "avx2 len={len} pattern={pattern}"
                );
                assert_eq!(
                    bitcount_auto(&bytes),
                    expected,
                    "auto len={len} pattern={pattern}"
                );

                for strategy in STRATEGIES {
                    assert_eq!(
                        bitcount_with_strategy(&bytes, strategy),
                        expected,
                        "strategy {strategy:?} len={len} pattern={pattern}"
                    );
                }
            }
        }
    }

    #[test]
    fn test_word_and_vector_boundaries() {
        let lengths = [
            0, 1, 7, 8, 9, 15, 16, 17, 31, 32, 33, 55, 56, 63, 64, 65, 95, 96, 127, 128, 129, 255,
            256, 257, 1023, 1024, 1025,
        ];

        for len in lengths {
            let ones = vec![0xFFu8; len];

            for strategy in STRATEGIES {
                assert_eq!(
                    bitcount_with_strategy(&ones, strategy),
                    len * 8,
                    "all-ones len={len} strategy={strategy:?}"
                );
            }

            assert_eq!(bitcount_auto(&ones), len * 8);

            let zeros = vec![0u8; len];

            assert_eq!(bitcount_auto(&zeros), 0);
            assert_eq!(bitcount_lookup_table(&zeros), 0);
        }
    }

    #[test]
    fn test_large_random_input_matches_reference() {
        let bytes = pattern_data(3, 1 << 20);
        let expected = reference(&bytes);

        assert_eq!(bitcount_lookup_table(&bytes), expected);
        assert_eq!(bitcount_popcnt(&bytes), expected);
        assert_eq!(bitcount_avx2(&bytes), expected);
        assert_eq!(bitcount_auto(&bytes), expected);
    }

    #[test]
    fn test_bit_count_table_matches_count_ones() {
        for value in 0..=u8::MAX {
            assert_eq!(
                BIT_COUNT_TABLE[value as usize],
                value.count_ones() as u8,
                "table entry {value}"
            );
        }
    }

    #[test]
    fn test_best_strategy_decision_table() {
        let cases = [
            (false, false, BitcountStrategy::LookupTable),
            (true, false, BitcountStrategy::Popcnt),
            (false, true, BitcountStrategy::Avx2),
            (true, true, BitcountStrategy::Avx2),
        ];

        for (has_popcnt, has_avx2, expected) in cases {
            let features = CpuFeatures {
                has_popcnt,
                has_avx2,
            };

            assert_eq!(
                features.best_strategy(),
                expected,
                "popcnt={has_popcnt} avx2={has_avx2}"
            );
        }
    }

    #[test]
    fn test_detected_features_match_best_strategy() {
        let features = CpuFeatures::detect();
        let expected = if features.has_avx2 {
            BitcountStrategy::Avx2
        } else if features.has_popcnt {
            BitcountStrategy::Popcnt
        } else {
            BitcountStrategy::LookupTable
        };

        assert_eq!(features.best_strategy(), expected);
    }
}
