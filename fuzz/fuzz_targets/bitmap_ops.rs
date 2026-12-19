#![no_main]

use libfuzzer_sys::fuzz_target;
use zumic::database::bitmap::{bitmap_compressed::CompressedBitmap, Bitmap};

fuzz_target!(|data: &[u8]| {
    // Interpret data as a sequence of operations.
    // Each op: 1 byte tag + up to 8 bytes offset + 1 byte value.
    // Offsets are bounded to keep allocations small and deterministic.
    const MAX_BITS: usize = 64 * 1024;

    let mut dense = Bitmap::new();
    let mut packed = CompressedBitmap::new();
    let mut i = 0;

    while i + 10 <= data.len() {
        let tag = data[i];
        let offset =
            (u64::from_le_bytes(data[i + 1..i + 9].try_into().unwrap()) as usize) % MAX_BITS;
        let value = data[i + 9] & 1 == 1;
        i += 10;

        match tag % 4 {
            0 => {
                let a = dense.set_bit(offset, value);
                let b = packed.set_bit(offset, value);
                assert_eq!(a, b, "set_bit mismatch at {offset}");
            }
            1 => {
                assert_eq!(
                    dense.get_bit(offset),
                    packed.get_bit(offset),
                    "get_bit mismatch at {offset}"
                );
            }
            2 => {
                let span = ((data[i.saturating_sub(1)] as usize) % 2048) + 1;
                let end = (offset + span).min(MAX_BITS);
                assert_eq!(
                    dense.bitcount(offset, end),
                    packed.bitcount(offset, end),
                    "bitcount mismatch in [{offset}, {end})"
                );
            }
            _ => {
                let end = (offset + 1024).min(MAX_BITS);
                assert_eq!(
                    dense.bitcount(0, end),
                    packed.bitcount(0, end),
                    "bitcount mismatch in [0, {end})"
                );
            }
        }
    }

    // Final invariant: full content matches.
    assert_eq!(packed.to_dense().bytes, dense.bytes);
});
