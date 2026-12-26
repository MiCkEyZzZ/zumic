//! Integration tests for `database::bitmap::bitmap_ops`.

use zumic::{
    database::{
        bitmap::{
            bitmap_compressed::CompressedBitmap,
            bitmap_error::OpsError,
            bitmap_ops::{
                bitop, bitop_into, bitop_metered, bitop_parallel, find_pattern_bytes, BitOp,
                BitPattern, LengthMode, OpsKind, OpsKindSnapshot, OpsMetrics, OpsSnapshot,
                PARALLEL_CHUNK_BYTES, PARALLEL_MIN_BYTES,
            },
        },
        MAX_BITMAP_BYTES,
    },
    Bitmap,
};

fn next(state: &mut u64) -> usize {
    *state ^= *state << 13;
    *state ^= *state << 7;
    *state ^= *state << 17;
    *state as usize
}

fn bit(
    bytes: &[u8],
    i: usize,
) -> bool {
    bytes[i / 8] >> (7 - i % 8) & 1 == 1
}

fn random_bitmap(
    state: &mut u64,
    len: usize,
) -> Bitmap {
    Bitmap {
        bytes: (0..len).map(|_| next(state) as u8).collect(),
        strategy: None,
    }
}

fn reference_fold(
    op: BitOp,
    inputs: &[&Bitmap],
    len: usize,
) -> Vec<u8> {
    let mut out = vec![0u8; len];

    for i in 0..len * 8 {
        let values = inputs
            .iter()
            .map(|b| i < b.bytes.len() * 8 && bit(&b.bytes, i));
        let result = match op {
            BitOp::And => values.clone().all(|v| v),
            BitOp::Or => values.clone().any(|v| v),
            BitOp::Xor => values.clone().filter(|&v| v).count() % 2 == 1,
            BitOp::Not => !values.clone().next().unwrap(),
        };

        if result {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }

    out
}

fn reference_shift(
    bytes: &[u8],
    n: usize,
    pick: impl Fn(usize, usize, usize) -> Option<usize>,
) -> Vec<u8> {
    let bits = bytes.len() * 8;
    let mut out = vec![0u8; bytes.len()];

    for i in 0..bits {
        if let Some(src) = pick(i, n, bits) {
            if bit(bytes, src) {
                out[i / 8] |= 0x80 >> (i % 8);
            }
        }
    }

    out
}

fn naive_find(
    haystack: &[u8],
    pattern: &[bool],
    start: usize,
    end: usize,
) -> Option<usize> {
    let end = end.min(haystack.len() * 8);
    let m = pattern.len();

    if end < m || start > end - m {
        return None;
    }

    (start..=end - m).find(|&p| (0..m).all(|j| bit(haystack, p + j) == pattern[j]))
}

fn patterned(
    seed: u64,
    len: usize,
) -> Vec<u8> {
    let mut state = seed;
    let mut bytes = Vec::with_capacity(len);

    while bytes.len() < len {
        let run = 1 + next(&mut state) % 40;
        let kind = next(&mut state) % 3;

        for _ in 0..run.min(len - bytes.len()) {
            bytes.push(match kind {
                0 => 0x00,
                1 => 0xFF,
                _ => next(&mut state) as u8,
            });
        }
    }

    bytes
}

fn bits_to_bytes(bits: &[bool]) -> Vec<u8> {
    let mut out = vec![0u8; bits.len().div_ceil(8)];

    for (i, &b) in bits.iter().enumerate() {
        if b {
            out[i / 8] |= 0x80 >> (i % 8);
        }
    }

    out
}

#[test]
fn test_multi_bitop_matches_reference() {
    let mut state = 11;

    for count in 1..=5 {
        let maps: Vec<Bitmap> = (0..count)
            .map(|_| {
                let len = 1 + next(&mut state) % 40;

                random_bitmap(&mut state, len)
            })
            .collect();
        let refs: Vec<&Bitmap> = maps.iter().collect();
        let longest = maps.iter().map(|m| m.bytes.len()).max().unwrap();
        let shortest = maps.iter().map(|m| m.bytes.len()).min().unwrap();

        for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
            let native_len = if op == BitOp::And { shortest } else { longest };

            assert_eq!(
                bitop(op, &refs, LengthMode::Native).unwrap().bytes,
                reference_fold(op, &refs, native_len),
                "{op:?} native x{count}"
            );

            assert_eq!(
                bitop(op, &refs, LengthMode::Longest).unwrap().bytes,
                reference_fold(op, &refs, longest),
                "{op:?} longest x{count}"
            );
        }
    }
}

#[test]
fn test_native_mode_matches_operators() {
    let mut state = 5;
    let a = random_bitmap(&mut state, 30);
    let b = random_bitmap(&mut state, 17);
    let c = random_bitmap(&mut state, 42);

    assert_eq!(
        bitop(BitOp::And, &[&a, &b, &c], LengthMode::Native)
            .unwrap()
            .bytes,
        (&(&a & &b) & &c).bytes
    );

    assert_eq!(
        bitop(BitOp::Or, &[&a, &b, &c], LengthMode::Native)
            .unwrap()
            .bytes,
        (&(&a | &b) | &c).bytes
    );
    assert_eq!(
        bitop(BitOp::Xor, &[&a, &b, &c], LengthMode::Native)
            .unwrap()
            .bytes,
        (&(&a ^ &b) ^ &c).bytes
    );
}

#[test]
fn test_not_and_errors() {
    let a = Bitmap {
        bytes: vec![0b1010_0000, 0xFF],
        strategy: None,
    };

    assert_eq!(
        bitop(BitOp::Not, &[&a], LengthMode::Native).unwrap().bytes,
        vec![0b0101_1111, 0x00]
    );
    assert_eq!(
        bitop(BitOp::Not, &[&a, &a], LengthMode::Native),
        Err(OpsError::NotRequiresOneInput { inputs: 2 })
    );
    assert_eq!(
        bitop(BitOp::And, &[], LengthMode::Native),
        Err(OpsError::NoInputs)
    );
}

#[test]
fn test_single_input_is_identity() {
    let mut state = 1;
    let a = random_bitmap(&mut state, 20);

    for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
        assert_eq!(bitop(op, &[&a], LengthMode::Native).unwrap(), a);
    }
}

#[test]
fn test_result_size_limit_is_checked_before_allocation() {
    let big = Bitmap {
        bytes: vec![0u8; MAX_BITMAP_BYTES + 1],
        strategy: None,
    };

    assert_eq!(
        bitop(BitOp::Or, &[&big], LengthMode::Native),
        Err(OpsError::ResultTooLarge {
            requested_bytes: MAX_BITMAP_BYTES + 1,
            limit_bytes: MAX_BITMAP_BYTES
        })
    );
}

#[test]
fn test_bitop_into_reuses_allocation_and_keeps_out_on_error() {
    let mut state = 3;
    let a = random_bitmap(&mut state, 100);
    let b = random_bitmap(&mut state, 60);
    let mut out = Bitmap {
        bytes: Vec::with_capacity(4096),
        strategy: None,
    };
    let ptr = out.bytes.as_ptr();

    bitop_into(&mut out, BitOp::Xor, &[&a, &b], LengthMode::Native).unwrap();

    assert_eq!(out.bytes, (&a ^ &b).bytes);
    assert_eq!(out.bytes.as_ptr(), ptr, "allocation was not reused");

    let before = out.bytes.clone();

    assert_eq!(
        bitop_into(&mut out, BitOp::Not, &[&a, &b], LengthMode::Native),
        Err(OpsError::NotRequiresOneInput { inputs: 2 })
    );
    assert_eq!(out.bytes, before);
}

#[test]
fn test_bitop_into_handles_aliased_input() {
    // Safe Rust prevents passing `&mut a` and `&a` to the same call; a raw
    // pointer models the aliasing an unsafe/FFI caller can produce.
    let mut state = 17;
    let b = random_bitmap(&mut state, 25);

    for op in [BitOp::And, BitOp::Or, BitOp::Xor, BitOp::Not] {
        for mode in [LengthMode::Native, LengthMode::Longest] {
            let mut a = random_bitmap(&mut state, 40);
            let original = a.clone();
            let ptr = std::ptr::from_ref(&a);
            // SAFETY: `ptr` points to a live `Bitmap`; `bitop_into` snapshots
            // overlapping inputs before resizing `out`.
            let alias: &Bitmap = unsafe { &*ptr };
            let aliased_inputs: Vec<&Bitmap> = if op == BitOp::Not {
                vec![alias]
            } else {
                vec![alias, &b]
            };
            let expected_inputs: Vec<&Bitmap> = if op == BitOp::Not {
                vec![&original]
            } else {
                vec![&original, &b]
            };
            let expected = bitop(op, &expected_inputs, mode).unwrap();

            bitop_into(&mut a, op, &aliased_inputs, mode).unwrap();

            assert_eq!(a, expected, "{op:?} {mode:?}");
        }
    }

    // An error must leave an aliased `out` untouched.
    let mut a = random_bitmap(&mut state, 40);
    let before = a.clone();
    let ptr = std::ptr::from_ref(&a);
    // SAFETY: `ptr` points to a live `Bitmap` and is not dereferenced after `a`
    // changes.
    let alias: &Bitmap = unsafe { &*ptr };

    assert_eq!(
        bitop_into(&mut a, BitOp::Not, &[alias, &b], LengthMode::Native),
        Err(OpsError::NotRequiresOneInput { inputs: 2 })
    );
    assert_eq!(a, before);
}

#[test]
fn test_in_place_matches_out_of_place() {
    let mut state = 9;
    let a_bitmap = random_bitmap(&mut state, 25);
    let b_bitmap = random_bitmap(&mut state, 40);
    let c_bitmap = random_bitmap(&mut state, 10);

    for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
        for mode in [LengthMode::Native, LengthMode::Longest] {
            let mut x = a_bitmap.clone();

            x.bitop_assign(op, &[&b_bitmap, &c_bitmap], mode).unwrap();

            assert_eq!(
                x,
                bitop(op, &[&a_bitmap, &b_bitmap, &c_bitmap], mode).unwrap(),
                "{op:?} {mode:?}"
            );
        }
    }

    let mut x = a_bitmap.clone();

    x.bitop_assign(BitOp::Not, &[], LengthMode::Native).unwrap();

    assert_eq!(
        x,
        bitop(BitOp::Not, &[&a_bitmap], LengthMode::Native).unwrap()
    );

    let mut x = a_bitmap.clone();

    assert_eq!(
        x.bitop_assign(BitOp::Not, &[&b_bitmap], LengthMode::Native),
        Err(OpsError::NotRequiresOneInput { inputs: 2 })
    );
    assert_eq!(x, a_bitmap);

    let mut y = a_bitmap.clone();

    y.not_in_place();

    assert_eq!(y, (!&a_bitmap));
}

#[test]
fn test_assign_operators_match_binary_operators() {
    let mut state = 4;
    let a = random_bitmap(&mut state, 33);
    let b = random_bitmap(&mut state, 12);

    let mut x = a.clone();

    x &= &b;

    assert_eq!(x, &a & &b);

    let mut x = a.clone();

    x |= &b;

    assert_eq!(x, &a | &b);

    let mut x = a.clone();

    x ^= &b;

    assert_eq!(x, &a ^ &b);

    // the other way round: the shorter one is the left operand
    let mut x = b.clone();

    x |= &a;

    assert_eq!(x, &b | &a);
}

#[test]
fn test_parallel_equals_sequential_on_long_inputs() {
    let mut state = 77;
    let len = PARALLEL_MIN_BYTES + PARALLEL_CHUNK_BYTES + 12_345;
    let a = random_bitmap(&mut state, len);
    let b = random_bitmap(&mut state, len - 1_000);
    let c = random_bitmap(&mut state, len + 777);

    for op in [BitOp::And, BitOp::Or, BitOp::Xor] {
        assert_eq!(
            bitop_parallel(op, &[&a, &b, &c], LengthMode::Native).unwrap(),
            bitop(op, &[&a, &b, &c], LengthMode::Native).unwrap(),
            "{op:?}"
        );
    }
    assert_eq!(
        bitop_parallel(BitOp::Not, &[&a], LengthMode::Native).unwrap(),
        bitop(BitOp::Not, &[&a], LengthMode::Native).unwrap()
    );
    assert_eq!(a.hamming_distance_parallel(&b), a.hamming_distance(&b));
}

#[test]
fn test_shifts_and_rotations_match_reference() {
    let mut state = 21;

    for len in 1..=9 {
        let original = random_bitmap(&mut state, len);

        for n in 0..=len * 8 + 9 {
            let mut x = original.clone();

            x.shift_left(n);

            assert_eq!(
                x.bytes,
                reference_shift(&original.bytes, n, |i, n, bits| (i + n < bits)
                    .then_some(i + n)),
                "shl len={len} n={n}"
            );

            let mut x = original.clone();

            x.shift_right(n);

            assert_eq!(
                x.bytes,
                reference_shift(&original.bytes, n, |i, n, _| (i >= n).then(|| i - n)),
                "shr len={len} n={n}"
            );

            let mut x = original.clone();

            x.rotate_left(n);

            assert_eq!(
                x.bytes,
                reference_shift(&original.bytes, n, |i, n, bits| Some((i + n) % bits)),
                "rol len={len} n={n}"
            );

            let mut x = original.clone();

            x.rotate_right(n);

            assert_eq!(
                x.bytes,
                reference_shift(&original.bytes, n, |i, n, bits| Some(
                    (i + bits - n % bits) % bits
                )),
                "ror len={len} n={n}"
            );
        }
    }
}

#[test]
fn test_shift_examples_and_empty() {
    let mut x = Bitmap {
        bytes: vec![0b1000_0001, 0b0000_0001],
        strategy: None,
    };

    x.shift_left(1);

    assert_eq!(x.bytes, vec![0b0000_0010, 0b0000_0010]);

    let mut x = Bitmap {
        bytes: vec![0b1000_0001, 0b0000_0001],
        strategy: None,
    };

    x.rotate_left(1);

    assert_eq!(x.bytes, vec![0b0000_0010, 0b0000_0011]);

    let mut empty = Bitmap::new();

    empty.shift_left(5);
    empty.shift_right(5);
    empty.rotate_left(5);
    empty.rotate_right(5);

    assert_eq!(empty.bytes, [] as [u8; 0]);
}

#[test]
fn test_rotation_roundtrip() {
    let mut state = 8;
    let original = random_bitmap(&mut state, 37);

    for n in [0, 1, 7, 8, 13, 100, 295, 296, 297, 10_000] {
        let mut x = original.clone();

        x.rotate_left(n);
        x.rotate_right(n);

        assert_eq!(x, original, "n={n}");
    }
}

#[test]
fn test_find_pattern_matches_naive() {
    let mut state = 31;

    for seed in 1..=3 {
        let haystack = patterned(seed, 200);
        let bm = Bitmap {
            bytes: haystack.clone(),
            strategy: None,
        };

        for m in [1usize, 2, 7, 8, 9, 31, 55, 56, 57, 63, 64, 65, 70, 130] {
            for round in 0..40 {
                // Half of the patterns are cut from the haystack, so they
                // really occur.
                let pattern: Vec<bool> = if round % 2 == 0 {
                    let at = next(&mut state) % (haystack.len() * 8 - m);

                    (0..m).map(|j| bit(&haystack, at + j)).collect()
                } else {
                    (0..m).map(|_| next(&mut state).is_multiple_of(2)).collect()
                };
                let pat = BitPattern::from_bytes(&bits_to_bytes(&pattern), m).unwrap();
                let start = next(&mut state) % (haystack.len() * 8 + 20);
                let end = start + next(&mut state) % (haystack.len() * 8);

                assert_eq!(
                    bm.find_pattern(&pat, start, end),
                    naive_find(&haystack, &pattern, start, end),
                    "m={m} start={start} end={end}"
                );
            }
        }
    }
}

#[test]
fn test_pattern_iteration_overlapping_and_not() {
    // 1111 contains 11 three times overlapping and twice without overlap
    let bm = Bitmap {
        bytes: vec![0b1111_0000],
        strategy: None,
    };
    let pat: BitPattern = "11".parse().unwrap();

    assert_eq!(
        bm.find_pattern_iter(&pat, true).collect::<Vec<_>>(),
        vec![0, 1, 2]
    );
    assert_eq!(
        bm.find_pattern_iter(&pat, false).collect::<Vec<_>>(),
        vec![0, 2]
    );
    assert_eq!(bm.count_pattern(&pat, true), 3);
    assert_eq!(bm.count_pattern(&pat, false), 2);

    let none: BitPattern = "101".parse().unwrap();

    assert_eq!(bm.count_pattern(&none, true), 0);
}

#[test]
fn test_pattern_across_byte_boundary_and_range_limits() {
    let bm = Bitmap {
        bytes: vec![0b0000_0001, 0b1000_0000],
        strategy: None,
    };
    let pat: BitPattern = "11".parse().unwrap();

    assert_eq!(bm.find_pattern(&pat, 0, 16), Some(7));
    // the occurrence must lie entirely inside the range
    assert_eq!(bm.find_pattern(&pat, 0, 8), None);
    assert_eq!(bm.find_pattern(&pat, 8, 16), None);
    assert_eq!(bm.find_pattern(&pat, 7, 9), Some(7));
    assert_eq!(bm.find_pattern(&pat, 0, usize::MAX), Some(7));
}

#[test]
fn test_pattern_constructors() {
    assert_eq!(
        "1010_0001".parse::<BitPattern>().unwrap(),
        BitPattern::from_bytes(&[0b1010_0001], 8).unwrap()
    );
    assert_eq!(
        BitPattern::from_u64(0b101, 3).unwrap(),
        "101".parse().unwrap()
    );
    assert_eq!(BitPattern::from_u64(u64::MAX, 64).unwrap().len(), 64);
    // unused trailing bits do not matter
    assert_eq!(
        BitPattern::from_bytes(&[0b1011_1111], 3).unwrap(),
        BitPattern::from_bytes(&[0b1010_0000], 3).unwrap()
    );
    assert_eq!("".parse::<BitPattern>(), Err(OpsError::EmptyPattern));
    assert_eq!("10x1".parse::<BitPattern>(), Err(OpsError::InvalidPattern));
    assert_eq!(
        BitPattern::from_bytes(&[0], 9),
        Err(OpsError::PatternTooLong {
            requested_bits: 9,
            available_bits: 8
        })
    );
    assert_eq!(BitPattern::from_u64(1, 0), Err(OpsError::InvalidPattern));
    assert_eq!(BitPattern::from_u64(1, 65), Err(OpsError::InvalidPattern));
}

#[test]
fn test_hamming_and_counts_match_materialized_results() {
    let mut state = 13;

    for (la, lb) in [
        (0, 0),
        (10, 10),
        (10, 3),
        (3, 10),
        (5000, 4096),
        (9000, 9000),
    ] {
        let a = random_bitmap(&mut state, la);
        let b = random_bitmap(&mut state, lb);

        assert_eq!(
            a.hamming_distance(&b),
            (&a ^ &b).bitcount_all(),
            "{la}/{lb}"
        );
        assert_eq!(a.and_count(&b), (&a & &b).bitcount_all(), "{la}/{lb}");
        assert_eq!(a.or_count(&b), (&a | &b).bitcount_all(), "{la}/{lb}");
        assert_eq!(a.hamming_distance(&b), b.hamming_distance(&a));
    }

    let a = random_bitmap(&mut state, 100);

    assert_eq!(a.hamming_distance(&a), 0);
}

#[test]
fn test_compressed_hamming_matches_dense() {
    let a = Bitmap {
        bytes: patterned(1, 30_000),
        strategy: None,
    };
    let b = Bitmap {
        bytes: patterned(2, 21_000),
        strategy: None,
    };

    assert_eq!(
        CompressedBitmap::from(&a).hamming_distance(&CompressedBitmap::from(&b)),
        a.hamming_distance(&b)
    );
}

#[test]
fn test_metrics_count_operations_and_allocations() {
    let metrics = OpsMetrics::new();
    let mut state = 2;
    let a = random_bitmap(&mut state, 1000);
    let b = random_bitmap(&mut state, 600);

    assert_eq!(metrics.snapshot(), OpsSnapshot::default());

    let out = bitop_metered(&metrics, BitOp::Or, &[&a, &b], LengthMode::Native, false).unwrap();
    let snap = metrics.snapshot();

    assert_eq!(snap.operations, 1);
    assert_eq!(snap.allocations, 1);
    assert_eq!(snap.bytes_processed, 1600);
    assert_eq!(snap.bytes_allocated, out.bytes.capacity() as u64);
    assert_eq!(snap.parallel_operations, 0);
    assert_eq!(snap.kind(OpsKind::Or).operations, 1);
    assert_eq!(snap.kind(OpsKind::And).operations, 0);
    assert_eq!(
        snap.by_kind.iter().map(|k| k.operations).sum::<u64>(),
        snap.operations
    );

    // a failed call records nothing
    assert!(bitop_metered(&metrics, BitOp::Not, &[&a, &b], LengthMode::Native, false).is_err());
    assert_eq!(metrics.snapshot().operations, 1);

    metrics.reset();

    assert_eq!(metrics.snapshot(), OpsSnapshot::default());
    assert!(OpsSnapshot::default().throughput_mib_per_sec().abs() < f64::EPSILON);
    assert!(OpsKindSnapshot::default().ops_per_sec().abs() < f64::EPSILON);
}

#[test]
fn test_thread_metrics_split_by_operation_kind() {
    let metrics = OpsMetrics::enable_thread();
    let mut state = 77;
    let a = random_bitmap(&mut state, 32);
    let b = random_bitmap(&mut state, 24);
    let pat: BitPattern = "101".parse().unwrap();

    bitop(BitOp::And, &[&a, &b], LengthMode::Native).unwrap();
    let mut out = a.clone();

    bitop_into(&mut out, BitOp::Xor, &[&a, &b], LengthMode::Native).unwrap();
    out.not_in_place();
    let _ = a.hamming_distance(&b);
    let _ = a.and_count(&b);
    let _ = a.or_count(&b);
    out.shift_left(1);
    out.rotate_right(1);
    let _ = a.find_pattern(&pat, 0, usize::MAX);
    let _ = a.count_pattern(&pat, true);
    let _ = find_pattern_bytes(&a.bytes, &pat, 0, usize::MAX);

    assert_eq!(
        a.find_pattern_iter(&pat, false).count(),
        a.count_pattern(&pat, false)
    );

    let snap = metrics.snapshot();

    OpsMetrics::disable_thread();

    assert_eq!(snap.kind(OpsKind::And).operations, 2);
    assert_eq!(snap.kind(OpsKind::Or).operations, 1);
    assert_eq!(snap.kind(OpsKind::Xor).operations, 1);
    assert_eq!(snap.kind(OpsKind::Not).operations, 1);
    assert_eq!(snap.kind(OpsKind::Hamming).operations, 1);
    assert_eq!(snap.kind(OpsKind::Shift).operations, 1);
    assert_eq!(snap.kind(OpsKind::Rotate).operations, 1);
    assert_eq!(snap.kind(OpsKind::Pattern).operations, 5);
    assert_eq!(snap.operations, 13);
    assert_eq!(
        snap.by_kind.iter().map(|k| k.operations).sum::<u64>(),
        snap.operations
    );
    assert!(snap.kind(OpsKind::And).busy_nanos > 0);
    assert!(snap.ops_per_sec() > 0.0);
    assert!(snap.kind(OpsKind::And).ops_per_sec() > 0.0);
    assert!(snap.bytes_processed > 0);
}

#[test]
fn test_thread_metrics_disabled_records_nothing() {
    let metrics = OpsMetrics::enable_thread();
    let a = Bitmap {
        bytes: vec![0b1010_1010],
        strategy: None,
    };

    OpsMetrics::disable_thread();
    bitop(BitOp::And, &[&a], LengthMode::Native).unwrap();
    assert_eq!(metrics.snapshot(), OpsSnapshot::default());

    // Enabling again installs a fresh, zeroed collector.
    let fresh = OpsMetrics::enable_thread();
    assert_eq!(fresh.snapshot(), OpsSnapshot::default());
    OpsMetrics::disable_thread();
}
