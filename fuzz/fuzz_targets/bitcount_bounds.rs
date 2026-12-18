#![no_main]

use libfuzzer_sys::fuzz_target;
use zumic::database::bitmap::{bitmap_compressed::CompressedBitmap, Bitmap};

fn bit(
    bytes: &[u8],
    i: usize,
) -> bool {
    bytes[i / 8] >> (7 - i % 8) & 1 == 1
}

fn naive_count(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> usize {
    let end = end.min(bytes.len().saturating_mul(8));
    if start >= end {
        return 0;
    }
    (start..end).filter(|&i| bit(bytes, i)).count()
}

fuzz_target!(|data: &[u8]| {
    if data.len() < 2 {
        return;
    }
    let selector = data[0];
    let bytes = &data[1..];
    let total_bits = bytes.len() * 8;

    let (start, end) = match selector % 7 {
        0 => (0, total_bits),
        1 => (0, 0),                               // empty at 0
        2 => (total_bits, total_bits),             // empty at end
        3 => (total_bits / 2, total_bits / 2),     // empty middle
        4 => (total_bits / 3, total_bits / 3 + 1), // single bit
        5 => (total_bits, total_bits + 1024),      // past the end
        _ => (total_bits / 4, total_bits * 3 / 4), // interior
    };

    let dense = Bitmap {
        bytes: bytes.to_vec(),
        strategy: None,
    };
    let packed = CompressedBitmap::from_bytes(bytes);

    let expect = naive_count(bytes, start, end);

    assert_eq!(dense.bitcount(start, end), expect, "dense [{start}, {end})");
    assert_eq!(
        packed.bitcount(start, end),
        expect,
        "packed [{start}, {end})"
    );

    // `bitcount_all` must agree with a full-range `bitcount`.
    let all = naive_count(bytes, 0, total_bits);
    assert_eq!(dense.bitcount_all(), all);
    assert_eq!(packed.bitcount_all(), all);
    assert_eq!(dense.bitcount(0, total_bits), all);
    assert_eq!(packed.bitcount(0, total_bits), all);

    // `end` clamping must never panic and must match the clamped oracle.
    let clamped_end = end.min(total_bits);
    assert_eq!(
        dense.bitcount(start, usize::MAX),
        naive_count(bytes, start, usize::MAX)
    );
    assert_eq!(
        packed.bitcount(start, usize::MAX),
        naive_count(bytes, start, usize::MAX)
    );
    assert_eq!(
        dense.bitcount(start, clamped_end),
        naive_count(bytes, start, clamped_end)
    );
    assert_eq!(
        packed.bitcount(start, clamped_end),
        naive_count(bytes, start, clamped_end)
    );
});
