#![no_main]

use libfuzzer_sys::fuzz_target;
use zumic::database::bitmap::{bitmap_compressed::AdaptiveBitmap, Bitmap};

fuzz_target!(|data: &[u8]| {
    // Bound offsets to keep allocations small and deterministic.
    const MAX_BITS: usize = 64 * 1024;

    let mut dense = Bitmap::new();
    let mut adaptive = AdaptiveBitmap::new();
    let mut i = 0;

    while i + 10 <= data.len() {
        let tag = data[i];
        let offset =
            (u64::from_le_bytes(data[i + 1..i + 9].try_into().unwrap()) as usize) % MAX_BITS;
        let value = data[i + 9] & 1 == 1;
        i += 10;

        match tag % 6 {
            0 => {
                let a = dense.set_bit(offset, value);
                let b = adaptive.set_bit(offset, value);
                assert_eq!(a, b, "set_bit old-value mismatch at {offset}");
            }
            1 => {
                assert_eq!(
                    dense.get_bit(offset),
                    adaptive.get_bit(offset),
                    "get_bit mismatch at {offset}"
                );
            }
            2 => {
                let end = offset.saturating_add(usize::from(value) * 1024).min(MAX_BITS);
                assert_eq!(
                    dense.bitcount(offset, end),
                    adaptive.bitcount(offset, end),
                    "bitcount mismatch in [{offset}, {end})"
                );
            }
            3 => {
                let end = offset.saturating_add(4096).min(MAX_BITS);
                assert_eq!(
                    dense.bitcount(0, end),
                    adaptive.bitcount(0, end),
                    "bitcount(0, {end}) mismatch"
                );
            }
            4 => {
                // Cross-check search results against the dense oracle.
                let end = offset.saturating_add(1024).min(MAX_BITS);
                assert_eq!(
                    adaptive.find_first_set(offset, end),
                    zumic::database::bitmap::bitmap_search::find_first_set_bytes(
                        dense.as_bytes(),
                        offset,
                        end,
                    ),
                );
            }
            _ => {
                let end = offset.saturating_add(1024).min(MAX_BITS);
                assert_eq!(
                    adaptive.find_last_set(offset, end),
                    zumic::database::bitmap::bitmap_search::find_last_set_bytes(
                        dense.as_bytes(),
                        offset,
                        end,
                    ),
                );
            }
        }
    }

    // Final invariant: adaptive storage must expose the same content as dense,
    // regardless of which representation it ended up in.
    assert_eq!(
        adaptive.stats().logical_bytes,
        dense.as_bytes().len(),
        "logical length mismatch"
    );

    let len_bits = dense.as_bytes().len() * 8;
    for bit in 0..len_bits {
        assert_eq!(
            adaptive.get_bit(bit),
            dense.get_bit(bit),
            "bit mismatch at {bit}"
        );
    }
});
