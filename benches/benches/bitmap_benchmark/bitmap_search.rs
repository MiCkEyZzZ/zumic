// Notes:
// - Search cost is position-dependent; "front/end/middle/miss" are different
//   cases, not interchangeable throughput numbers.
// - For stable numbers, reduce CPU noise (idle machine, fixed freq/turbo off,
//   e.g. `taskset -c 0`) and consider: `cargo bench -p zumic-benchmark --bench
//   zumic-benchmark -- --warm-up-time 5 --measurement-time 10`

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion};
use zumic::database::bitmap::{
    bitmap_compressed::AdaptiveBitmap,
    bitmap_search::{
        find_first_clear_bytes, find_first_set_bytes, find_last_clear_bytes, find_last_set_bytes,
    },
    bitmap_simd::bitcount_auto,
};

const SIZES: &[(&str, usize)] = &[("1KiB", 1024), ("64KiB", 64 * 1024), ("1MiB", 1024 * 1024)];

fn make_bytes(
    len: usize,
    set_bit: Option<usize>,
) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    if let Some(bit) = set_bit {
        assert!(bit < len * 8);
        bytes[bit / 8] |= 0x80 >> (bit % 8);
    }
    bytes
}

fn make_bytes_inverted(
    len: usize,
    clear_bit: Option<usize>,
) -> Vec<u8> {
    let mut bytes = vec![0xFFu8; len];
    if let Some(bit) = clear_bit {
        assert!(bit < len * 8);
        bytes[bit / 8] &= !(0x80 >> (bit % 8));
    }
    bytes
}

/// Deterministic 50%-filled bitmap (alternating 0b10101010 / 0b01010101 bytes).
fn make_bytes_50pct(len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| if i % 2 == 0 { 0xAA } else { 0x55 })
        .collect()
}

/// 50%-filled bitmap: first half zero, second half all ones.
fn make_bytes_split_50pct(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    for b in &mut bytes[len / 2..] {
        *b = 0xFF;
    }
    bytes
}

/// Naive byte-by-byte forward scan baseline (no word/AVX skipping).
fn naive_first_set_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));
    if start >= end {
        return None;
    }
    let first = start / 8;
    let last = (end - 1) / 8;
    let mut i = first;
    while i <= last {
        let mut b = bytes[i];
        if i == first {
            b &= 0xFFu8 >> (start % 8);
        }
        if i == last {
            let shift = 8 - ((end - 1) % 8 + 1);
            b &= 0xFFu8 << shift;
        }
        if b != 0 {
            return Some(i * 8 + b.leading_zeros() as usize);
        }
        i += 1;
    }
    None
}

/// Naive byte-by-byte reverse scan baseline (no word/AVX skipping).
fn naive_last_set_bytes(
    bytes: &[u8],
    start: usize,
    end: usize,
) -> Option<usize> {
    let end = end.min(bytes.len().saturating_mul(8));
    if start >= end {
        return None;
    }
    let first = start / 8;
    let last = (end - 1) / 8;
    let mut i = last as isize;
    while i >= first as isize {
        let idx = i as usize;
        let mut b = bytes[idx];
        if idx == first {
            b &= 0xFFu8 >> (start % 8);
        }
        if idx == last {
            let shift = 8 - ((end - 1) % 8 + 1);
            b &= 0xFFu8 << shift;
        }
        if b != 0 {
            return Some(idx * 8 + (7 - b.trailing_zeros() as usize));
        }
        i -= 1;
    }
    None
}
fn bench_dense_first_set(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_first_set");

    for &(label, len) in SIZES {
        let total_bits = len * 8;

        let cases: [(&str, Option<usize>); 4] = [
            ("front", Some(0)),
            ("middle", Some(total_bits / 2)),
            ("end", Some(total_bits - 1)),
            ("miss", None),
        ];

        for (name, pos) in cases {
            let bytes = make_bytes(len, pos);
            let end = total_bits;
            group.bench_with_input(BenchmarkId::new(name, label), &label, |b, _| {
                b.iter(|| black_box(find_first_set_bytes(black_box(&bytes), 0, end)));
            });
        }
    }

    group.finish();
}

fn bench_dense_first_clear(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_first_clear");

    for &(label, len) in SIZES {
        let total_bits = len * 8;

        let cases: [(&str, Option<usize>); 4] = [
            ("front", Some(0)),
            ("middle", Some(total_bits / 2)),
            ("end", Some(total_bits - 1)),
            ("miss", None),
        ];

        for (name, pos) in cases {
            let bytes = make_bytes_inverted(len, pos);
            let end = total_bits;
            group.bench_with_input(BenchmarkId::new(name, label), &label, |b, _| {
                b.iter(|| black_box(find_first_clear_bytes(black_box(&bytes), 0, end)));
            });
        }
    }

    group.finish();
}

fn bench_dense_last_set(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_last_set");

    for &(label, len) in SIZES {
        let total_bits = len * 8;

        // NOTE: reverse search cost depends on answer position, not just bitmap
        // size. `end` is best case (first probed byte matches). `front` is a
        // near-worst case: the match is at the beginning, but `last_set` must
        // still scan the whole range backward to prove there is no later set
        // bit, so `front` and `miss` have similar cost.
        let cases: [(&str, Option<usize>); 4] = [
            ("front", Some(0)),
            ("middle", Some(total_bits / 2)),
            ("end", Some(total_bits - 1)),
            ("miss", None),
        ];

        for (name, pos) in cases {
            let bytes = make_bytes(len, pos);
            let end = total_bits;
            group.bench_with_input(BenchmarkId::new(name, label), &label, |b, _| {
                b.iter(|| black_box(find_last_set_bytes(black_box(&bytes), 0, end)));
            });
        }
    }

    group.finish();
}

fn bench_dense_last_clear(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_last_clear");

    for &(label, len) in SIZES {
        let total_bits = len * 8;

        // NOTE: reverse search cost depends on answer position, not just bitmap
        // size. `end` is best case, `front`/`miss` are near-worst cases because
        // the scan must traverse the range backward to prove no later match.
        let cases: [(&str, Option<usize>); 4] = [
            ("front", Some(0)),
            ("middle", Some(total_bits / 2)),
            ("end", Some(total_bits - 1)),
            ("miss", None),
        ];

        for (name, pos) in cases {
            let bytes = make_bytes_inverted(len, pos);
            let end = total_bits;
            group.bench_with_input(BenchmarkId::new(name, label), &label, |b, _| {
                b.iter(|| black_box(find_last_clear_bytes(black_box(&bytes), 0, end)));
            });
        }
    }

    group.finish();
}

fn build_sparse_bitmap(
    count: usize,
    step: usize,
) -> AdaptiveBitmap {
    let mut bm = AdaptiveBitmap::new();
    for i in 0..count {
        bm.set_bit(i * step, true);
    }
    bm
}

fn build_run_bitmap(runs: &[(usize, usize)]) -> AdaptiveBitmap {
    let mut bm = AdaptiveBitmap::new();
    for &(start, len) in runs {
        for bit in start..start + len {
            bm.set_bit(bit, true);
        }
    }
    bm
}

fn build_dense_bitmap(
    len_bits: usize,
    set_every: usize,
) -> AdaptiveBitmap {
    let mut bm = AdaptiveBitmap::new();
    let mut bit = 0;
    while bit < len_bits {
        bm.set_bit(bit, true);
        bit += set_every;
    }
    bm
}

fn bench_adaptive_first_set(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/adaptive_first_set");

    let sparse = build_sparse_bitmap(1024, 1024); // bits far apart
    let runs = build_run_bitmap(&[(100_000, 10_000), (500_000, 10_000), (900_000, 10_000)]);
    let dense = build_dense_bitmap(1_000_000, 3);
    let empty = AdaptiveBitmap::new();

    let sparse_end = 1024 * 1024 + 1;
    let runs_end = 1_000_000;
    let dense_end = 1_000_000;

    group.bench_function("sparse/miss", |b| {
        b.iter(|| black_box(empty.find_first_set(0, sparse_end)));
    });
    group.bench_function("sparse/hit_middle", |b| {
        let start = 500 * 1024;
        b.iter(|| black_box(sparse.find_first_set(black_box(start), sparse_end)));
    });
    group.bench_function("runs/hit", |b| {
        b.iter(|| black_box(runs.find_first_set(black_box(400_000), runs_end)));
    });
    group.bench_function("runs/miss_tail", |b| {
        b.iter(|| black_box(runs.find_first_set(black_box(910_001), runs_end)));
    });
    group.bench_function("dense/hit_front", |b| {
        b.iter(|| black_box(dense.find_first_set(0, dense_end)));
    });
    group.bench_function("dense/hit_middle", |b| {
        b.iter(|| black_box(dense.find_first_set(black_box(500_000), dense_end)));
    });

    group.finish();
}

fn bench_adaptive_first_clear(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/adaptive_first_clear");

    // Mostly set, with one clear hole far from the start: `first_clear` must
    // scan past many set bits before it finds the hole (pathological case).
    let mut mostly_set = AdaptiveBitmap::new();
    for i in 0..200_000usize {
        mostly_set.set_bit(i, true);
    }
    mostly_set.set_bit(150_000, false);

    let sparse = build_sparse_bitmap(1024, 1024);
    let runs = build_run_bitmap(&[(0, 100_000), (100_001, 100_000)]); // gap at 100_000

    // Deterministic full bitmap (same range, no hole) to keep repr stable
    // across runs; cloning+patching `mostly_set` can flip adaptive repr.
    let mut full = AdaptiveBitmap::new();
    for i in 0..200_000usize {
        full.set_bit(i, true);
    }

    group.bench_function("mostly_set/hole", |b| {
        b.iter(|| black_box(mostly_set.find_first_clear(0, 200_000)));
    });
    group.bench_function("mostly_set/miss", |b| {
        b.iter(|| black_box(full.find_first_clear(0, 200_000)));
    });
    group.bench_function("sparse/first_gap", |b| {
        b.iter(|| black_box(sparse.find_first_clear(0, 1024 * 1024 + 1)));
    });
    group.bench_function("runs/gap", |b| {
        b.iter(|| black_box(runs.find_first_clear(0, 200_001)));
    });

    group.finish();
}

fn bench_adaptive_last_set(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/adaptive_last_set");

    let sparse = build_sparse_bitmap(1024, 1024);
    let runs = build_run_bitmap(&[(100_000, 10_000), (500_000, 10_000), (900_000, 10_000)]);
    let dense = build_dense_bitmap(1_000_000, 3);
    let end = 1_100_000usize;

    group.bench_function("sparse/hit", |b| {
        b.iter(|| black_box(sparse.find_last_set(0, end)));
    });
    group.bench_function("runs/hit", |b| {
        b.iter(|| black_box(runs.find_last_set(0, 1_000_000)));
    });
    group.bench_function("runs/before_window", |b| {
        b.iter(|| black_box(runs.find_last_set(0, black_box(100_000))));
    });
    group.bench_function("dense/hit_end", |b| {
        b.iter(|| black_box(dense.find_last_set(0, 1_000_000)));
    });

    group.finish();
}

fn bench_adaptive_last_clear(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/adaptive_last_clear");

    // Pathological for `last_clear`: almost all bits are set, so reverse scan
    // walks most of the range before reaching the single hole. This shows that
    // adaptive representation does not help when the answer is far from the
    // scan direction's start.
    let mut mostly_set = AdaptiveBitmap::new();
    for i in 0..200_000usize {
        mostly_set.set_bit(i, true);
    }
    mostly_set.set_bit(150_000, false);

    let sparse = build_sparse_bitmap(1024, 1024);
    let runs = build_run_bitmap(&[(0, 100_000), (100_001, 100_000)]); // gap at 100_000

    group.bench_function("mostly_set/hole", |b| {
        b.iter(|| black_box(mostly_set.find_last_clear(0, 200_000)));
    });
    group.bench_function("sparse/last_gap", |b| {
        b.iter(|| black_box(sparse.find_last_clear(0, 1024 * 1024 + 1)));
    });
    group.bench_function("runs/gap", |b| {
        b.iter(|| black_box(runs.find_last_clear(0, 200_001)));
    });

    group.finish();
}

fn bench_dense_narrow_range(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_narrow_range");
    let len = 1024 * 1024;
    let total_bits = len * 8;
    let bytes = make_bytes(len, Some(total_bits / 2 + 123));

    // Search in a narrow window around the target - measures probe/range logic,
    // not just long scans.
    let start = total_bits / 2;
    let end = start + 1024;
    group.bench_function("first_set_window_1024", |b| {
        b.iter(|| black_box(find_first_set_bytes(black_box(&bytes), start, end)));
    });
    group.bench_function("last_set_window_1024", |b| {
        b.iter(|| black_box(find_last_set_bytes(black_box(&bytes), start, end)));
    });

    group.finish();
}

fn bench_dense_vs_naive(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_vs_naive");

    for &(label, len) in SIZES {
        let total_bits = len * 8;
        let miss = make_bytes(len, None);
        let middle = make_bytes(len, Some(total_bits / 2));

        group.bench_with_input(
            BenchmarkId::new("first_set_optimized/miss", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_first_set_bytes(black_box(&miss), 0, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("first_set_naive/miss", label),
            &label,
            |b, _| {
                b.iter(|| black_box(naive_first_set_bytes(black_box(&miss), 0, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("last_set_optimized/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_last_set_bytes(black_box(&middle), 0, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("last_set_naive/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(naive_last_set_bytes(black_box(&middle), 0, total_bits)));
            },
        );
    }

    group.finish();
}

fn naive_bitcount_u64(bytes: &[u8]) -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    while i + 8 <= bytes.len() {
        let mut chunk = [0u8; 8];
        chunk.copy_from_slice(&bytes[i..i + 8]);
        count += u64::from_le_bytes(chunk).count_ones() as usize;
        i += 8;
    }
    while i < bytes.len() {
        count += bytes[i].count_ones() as usize;
        i += 1;
    }
    count
}

fn bench_bitcount(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/bitcount");

    for &(label, len) in SIZES {
        // Mixed pattern: not all-zero/all-one, to avoid trivial shortcuts.
        let mut bytes = vec![0u8; len];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = ((i * 131) ^ (i >> 3)) as u8;
        }

        group.bench_with_input(BenchmarkId::new("auto", label), &label, |b, _| {
            b.iter(|| black_box(bitcount_auto(black_box(&bytes))));
        });
        group.bench_with_input(
            BenchmarkId::new("naive_u64_count_ones", label),
            &label,
            |b, _| {
                b.iter(|| black_box(naive_bitcount_u64(black_box(&bytes))));
            },
        );
    }

    group.finish();
}

fn bench_dense_50pct(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitpos/dense_50pct");

    for &(label, len) in SIZES {
        let bytes = make_bytes_50pct(len);
        let total_bits = len * 8;
        let mid = total_bits / 2;

        // Realistic dense data (50% set). Searches start at middle so the
        // answer is found quickly within dense data, unlike the 1-bit cases.
        group.bench_with_input(
            BenchmarkId::new("alternating/first_set/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_first_set_bytes(black_box(&bytes), mid, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("alternating/first_clear/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_first_clear_bytes(black_box(&bytes), mid, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("alternating/last_set/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_last_set_bytes(black_box(&bytes), 0, mid)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("alternating/last_clear/middle", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_last_clear_bytes(black_box(&bytes), 0, mid)));
            },
        );

        // 50% overall: first half zeros, second half ones. Exercises a real
        // scan through dense regions (not a 1-bit-in-zeros haystack).
        let split = make_bytes_split_50pct(len);
        group.bench_with_input(
            BenchmarkId::new("split/first_set/from_start", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_first_set_bytes(black_box(&split), 0, total_bits)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("split/last_clear/from_end", label),
            &label,
            |b, _| {
                b.iter(|| black_box(find_last_clear_bytes(black_box(&split), 0, total_bits)));
            },
        );
    }

    group.finish();
}
criterion_group!(
    benches,
    bench_dense_first_set,
    bench_dense_first_clear,
    bench_dense_last_set,
    bench_dense_last_clear,
    bench_dense_narrow_range,
    bench_dense_50pct,
    bench_dense_vs_naive,
    bench_adaptive_first_set,
    bench_adaptive_first_clear,
    bench_adaptive_last_set,
    bench_adaptive_last_clear,
    bench_bitcount,
);
criterion_main!(benches);
