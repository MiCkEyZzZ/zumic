// Notes:
// - Throughput by op/size, sequential vs parallel break-even, and in-place vs
//   allocating paths for `database::bitmap::bitmap_ops`.
// - Run with: `cargo bench -p zumic-benchmark -- "bitmap/ops"`
// - The parallel path needs the feature: `cargo bench -p zumic-benchmark
//   --features parallel -- "seq_vs_par"`

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BatchSize, BenchmarkId, Criterion, Throughput};
use zumic::{
    database::bitmap::bitmap_ops::{
        bitop, bitop_into, bitop_parallel, BitOp, LengthMode, PARALLEL_MIN_BYTES,
    },
    Bitmap,
};

const SIZES: &[usize] = &[1024, 64 * 1024, PARALLEL_MIN_BYTES, 4 * PARALLEL_MIN_BYTES];
const OPS: &[BitOp] = &[BitOp::And, BitOp::Or, BitOp::Xor, BitOp::Not];

fn make_bitmap(
    len: usize,
    seed: u64,
) -> Bitmap {
    let mut state = seed;
    let bytes = (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state << 7;
            state ^= state << 17;
            state as u8
        })
        .collect();

    Bitmap {
        bytes,
        strategy: None,
    }
}

fn bench_throughput_by_op_and_size(c: &mut Criterion) {
    for &op in OPS {
        let mut group = c.benchmark_group(format!("bitmap/ops/{op:?}"));

        for &len in SIZES {
            let a = make_bitmap(len, 1);
            let b = make_bitmap(len, 2);
            let inputs: Vec<&Bitmap> = if op == BitOp::Not {
                vec![&a]
            } else {
                vec![&a, &b]
            };

            group.throughput(Throughput::Bytes((len * inputs.len()) as u64));
            group.bench_with_input(
                BenchmarkId::from_parameter(len),
                &inputs,
                |bencher, inputs| {
                    bencher.iter(|| black_box(bitop(op, inputs, LengthMode::Native).unwrap()));
                },
            );
        }

        group.finish();
    }
}

fn bench_sequential_vs_parallel(c: &mut Criterion) {
    let sizes = [
        1024,
        64 * 1024,
        PARALLEL_MIN_BYTES / 2,
        PARALLEL_MIN_BYTES,
        2 * PARALLEL_MIN_BYTES,
    ];
    let mut group = c.benchmark_group("bitmap/ops/seq_vs_par");

    for &len in &sizes {
        let a = make_bitmap(len, 3);
        let b = make_bitmap(len, 4);
        let inputs = [&a, &b];

        group.throughput(Throughput::Bytes((2 * len) as u64));
        group.bench_with_input(
            BenchmarkId::new("bitop_sequential", len),
            &inputs,
            |bencher, inputs| {
                bencher.iter(|| black_box(bitop(BitOp::Xor, inputs, LengthMode::Native).unwrap()));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("bitop_parallel", len),
            &inputs,
            |bencher, inputs| {
                bencher.iter(|| {
                    black_box(bitop_parallel(BitOp::Xor, inputs, LengthMode::Native).unwrap())
                });
            },
        );
        group.bench_with_input(
            BenchmarkId::new("hamming_sequential", len),
            &inputs,
            |bencher, [a, b]| {
                bencher.iter(|| black_box(a.hamming_distance(b)));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("hamming_parallel", len),
            &inputs,
            |bencher, [a, b]| {
                bencher.iter(|| black_box(a.hamming_distance_parallel(b)));
            },
        );
    }

    group.finish();
}

fn bench_in_place_vs_allocating(c: &mut Criterion) {
    let mut group = c.benchmark_group("bitmap/ops/in_place_vs_allocating");

    for &len in &[1024, 64 * 1024, PARALLEL_MIN_BYTES] {
        let a = make_bitmap(len, 5);
        let b = make_bitmap(len, 6);

        group.throughput(Throughput::Bytes((2 * len) as u64));
        group.bench_with_input(
            BenchmarkId::new("allocating_bitop", len),
            &(&a, &b),
            |bencher, &(a, b)| {
                bencher.iter(|| black_box(bitop(BitOp::Or, &[a, b], LengthMode::Native).unwrap()));
            },
        );
        group.bench_with_input(
            BenchmarkId::new("bitop_into", len),
            &(&a, &b),
            |bencher, &(a, b)| {
                bencher.iter_batched(
                    || a.clone(),
                    |mut out| {
                        bitop_into(&mut out, BitOp::Or, &[a, b], LengthMode::Native).unwrap();
                        black_box(out)
                    },
                    BatchSize::LargeInput,
                );
            },
        );
        group.bench_with_input(
            BenchmarkId::new("bitop_assign", len),
            &(&a, &b),
            |bencher, &(a, b)| {
                bencher.iter_batched(
                    || a.clone(),
                    |mut out| {
                        out.bitop_assign(BitOp::Or, &[b], LengthMode::Native)
                            .unwrap();
                        black_box(out)
                    },
                    BatchSize::LargeInput,
                );
            },
        );
    }

    group.finish();
}

criterion_group!(
    benches,
    bench_throughput_by_op_and_size,
    bench_sequential_vs_parallel,
    bench_in_place_vs_allocating
);
criterion_main!(benches);
