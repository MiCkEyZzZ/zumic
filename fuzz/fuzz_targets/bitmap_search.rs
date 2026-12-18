#![no_main]

use libfuzzer_sys::fuzz_target;
use zumic::database::bitmap::{
    bitmap_compressed::CompressedBitmap,
    bitmap_search::{
        find_first_clear_bytes, find_first_set_bytes, find_last_clear_bytes, find_last_set_bytes,
    },
};

/// MSB-first bit read, matching the crate's byte convention.
fn bit(
    bytes: &[u8],
    i: usize,
) -> bool {
    bytes[i / 8] >> (7 - i % 8) & 1 == 1
}

fn naive(
    bytes: &[u8],
    start: usize,
    end: usize,
    target: bool,
    forward: bool,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));
    if start >= end {
        return None;
    }
    let mut range = start..end;

    if forward {
        range.find(|&i| bit(bytes, i) == target)
    } else {
        range.rfind(|&i| bit(bytes, i) == target)
    }
}

fuzz_target!(|data: &[u8]| {
    // First byte selects the range shape; the rest is the bitmap payload.
    if data.len() < 2 {
        return;
    }
    let selector = data[0];
    let bytes = &data[1..];
    let total_bits = bytes.len() * 8;

    // Derive a start/end pair from the selector and a second byte, covering
    // empty, reversed, out-of-range, and normal windows.
    let (start, end) = match selector % 5 {
        0 => (0, total_bits),                  // full range
        1 => (total_bits / 2, total_bits),     // tail
        2 => (total_bits, total_bits + 100),   // past the end
        3 => (total_bits / 3, total_bits / 3), // empty
        _ => {
            let s = usize::from(data[1]) * total_bits / 256;
            let e = s + usize::from(data[1]).max(1) * 7;
            (s, e) // narrow window
        }
    };

    let expect_first_set = naive(bytes, start, end, true, true);
    let expect_first_clear = naive(bytes, start, end, false, true);
    let expect_last_set = naive(bytes, start, end, true, false);
    let expect_last_clear = naive(bytes, start, end, false, false);

    assert_eq!(find_first_set_bytes(bytes, start, end), expect_first_set);
    assert_eq!(
        find_first_clear_bytes(bytes, start, end),
        expect_first_clear
    );
    assert_eq!(find_last_set_bytes(bytes, start, end), expect_last_set);
    assert_eq!(find_last_clear_bytes(bytes, start, end), expect_last_clear);

    // Same window through the compressed representation, which must agree
    // with the dense oracle for every search function.
    let packed = CompressedBitmap::from_bytes(bytes);

    assert_eq!(packed.find_first_set(start, end), expect_first_set);
    assert_eq!(packed.find_first_clear(start, end), expect_first_clear);
    assert_eq!(packed.find_last_set(start, end), expect_last_set);
    assert_eq!(packed.find_last_clear(start, end), expect_last_clear);

    // Convenience accessors must agree with the dense oracle on the full range.
    assert_eq!(packed.first_set(), naive(bytes, 0, total_bits, true, true));
    assert_eq!(packed.last_set(), naive(bytes, 0, total_bits, true, false));
});

