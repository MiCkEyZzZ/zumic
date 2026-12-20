//! Integration tests for bitmap bit-field operations.

use zumic::{
    database::{
        bitmap::error::FieldError,
        bitmap_compressed::{AdaptiveBitmap, CompressedBitmap},
        bitmap_field::{
            bitfield, decr_field, get_field, incr_field, set_field, Alignment, Endianness,
            FieldOffset, FieldOp, FieldOptions, FieldType, Overflow, MAX_FIELD_END_BITS,
        },
    },
    Bitmap,
};

const BIG: FieldOptions = FieldOptions {
    endian: Endianness::Big,
    alignment: Alignment::Any,
};

const LITTLE: FieldOptions = FieldOptions {
    endian: Endianness::Little,
    alignment: Alignment::Any,
};

fn bit(
    bytes: &[u8],
    i: usize,
) -> bool {
    bytes
        .get(i / 8)
        .is_some_and(|b| (b >> (7 - i % 8)) & 1 == 1)
}

fn reference(
    bytes: &[u8],
    offset: usize,
    width: usize,
    little: bool,
) -> u64 {
    let mut value = 0u64;
    if little {
        let groups = width.div_ceil(8);
        for j in 0..groups {
            let size = if j + 1 < groups {
                8
            } else {
                width - 8 * (groups - 1)
            };
            let mut group = 0u64;
            for k in 0..size {
                group = (group << 1) | u64::from(bit(bytes, offset + 8 * j + k));
            }
            value |= group << (8 * j);
        }
    } else {
        for i in 0..width {
            value = (value << 1) | u64::from(bit(bytes, offset + i));
        }
    }
    value
}

fn sign_extend(
    raw: u64,
    width: u8,
) -> i128 {
    let shift = 128 - u32::from(width);
    ((i128::from(raw)) << shift) >> shift
}

fn mask(width: u8) -> u64 {
    if width == 64 {
        u64::MAX
    } else {
        (1u64 << width) - 1
    }
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn test_byte_level_layout_contract_msb_first() {
    let mut bm = Bitmap::new();
    // bit 0 is MSB of first byte
    bm.set_field(0, FieldType::new(false, 1).unwrap(), 1, Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(bm.bytes, vec![0b1000_0000]);

    let mut bm = Bitmap::new();
    bm.set_field(7, FieldType::new(false, 1).unwrap(), 1, Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(bm.bytes, vec![0b0000_0001]);

    // field crosses byte boundary, MSB-first across bytes
    let mut bm = Bitmap::new();
    bm.set_field(4, FieldType::U8, 0xAB, Overflow::Fail, BIG)
        .unwrap();
    // 0xAB = 1010_1011 placed at bits 4..12
    assert_eq!(bm.bytes, vec![0b0000_1010, 0b1011_0000]);
    assert_eq!(bm.get_field(4, FieldType::U8, BIG).unwrap(), 0xAB);
}

#[test]
fn test_round_trip_matrix_widths_1_to_64_offsets_0_to_15() {
    for width in 1u8..=64 {
        let ty_u = FieldType::new(false, width).unwrap();
        let ty_i = FieldType::new(true, width).unwrap();
        let unsigned_val =
            (0xA5A5_A5A5_A5A5_A5A5u64 ^ (u64::from(width) * 0x9E37_79B9)) & mask(width);
        let signed_raw = (0x8000_0000_0000_0000u64 ^ (u64::from(width) * 0x1337)) & mask(width);
        let signed_val = sign_extend(signed_raw, width);

        for offset in 0usize..=15 {
            let mut bm = Bitmap::new();
            let old = bm
                .set_field(offset, ty_u, i128::from(unsigned_val), Overflow::Fail, BIG)
                .unwrap();
            assert_eq!(old, 0, "old u{width} @{offset}");
            assert_eq!(
                bm.get_field(offset, ty_u, BIG).unwrap(),
                i128::from(unsigned_val)
            );

            for i in 0..(offset + usize::from(width) + 8) {
                if i < offset || i >= offset + usize::from(width) {
                    assert!(
                        !bit(&bm.bytes, i),
                        "neighbor bit {i} set for u{width} @{offset}"
                    );
                }
            }

            let mut bm = Bitmap::new();
            let old = bm
                .set_field(offset, ty_i, signed_val, Overflow::Fail, BIG)
                .unwrap();
            assert_eq!(old, 0);
            assert_eq!(bm.get_field(offset, ty_i, BIG).unwrap(), signed_val);
        }
    }
}

#[test]
fn test_little_endian_round_trip_aligned_byte_multiples() {
    for &width in &[8u8, 16, 24, 32, 40, 48, 56, 64] {
        let ty = FieldType::new(false, width).unwrap();
        let value = 0x0123_4567_89AB_CDEFu64 & mask(width);
        for offset in [0usize, 8, 16, 24] {
            let mut bm = Bitmap::new();
            bm.set_field(offset, ty, i128::from(value), Overflow::Fail, LITTLE)
                .unwrap();
            assert_eq!(bm.get_field(offset, ty, LITTLE).unwrap(), i128::from(value));
            assert_eq!(
                reference(&bm.bytes, offset, usize::from(width), true),
                value
            );
        }
    }
}

#[test]
fn test_little_endian_rejected_for_unaligned_or_non_byte_width() {
    let mut bm = Bitmap::new();
    let u5 = FieldType::new(false, 5).unwrap();
    assert_eq!(
        bm.get_field(0, u5, LITTLE),
        Err(FieldError::UnsupportedLittleEndian {
            offset: 0,
            width: 5
        })
    );
    assert_eq!(
        bm.set_field(1, FieldType::U8, 1, Overflow::Fail, LITTLE),
        Err(FieldError::UnsupportedLittleEndian {
            offset: 1,
            width: 8
        })
    );
    assert!(bm.bytes.is_empty());
}

#[test]
fn test_overflow_boundaries_for_each_policy() {
    let i8t = FieldType::I8;
    let mut bm = Bitmap::new();
    // WRAP
    bm.set_field(0, i8t, 127, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, i8t, 1, Overflow::Wrap, BIG).unwrap(), -128);
    bm.set_field(0, i8t, -128, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, i8t, -1, Overflow::Wrap, BIG).unwrap(), 127);
    // SAT
    bm.set_field(0, i8t, 127, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, i8t, 1, Overflow::Sat, BIG).unwrap(), 127);
    bm.set_field(0, i8t, -128, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, i8t, -1, Overflow::Sat, BIG).unwrap(), -128);
    // FAIL (both ends) - unchanged on error
    bm.set_field(0, i8t, 127, Overflow::Fail, BIG).unwrap();
    let before = bm.bytes.clone();
    assert_eq!(
        bm.incr_field(0, i8t, 1, Overflow::Fail, BIG),
        Err(FieldError::Overflow)
    );
    assert_eq!(bm.bytes, before);
    bm.set_field(0, i8t, -128, Overflow::Fail, BIG).unwrap();
    let before = bm.bytes.clone();
    assert_eq!(
        bm.incr_field(0, i8t, -1, Overflow::Fail, BIG),
        Err(FieldError::Overflow)
    );
    assert_eq!(bm.bytes, before);

    // unsigned boundaries
    let u8t = FieldType::U8;
    bm.set_field(0, u8t, 255, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, u8t, 1, Overflow::Wrap, BIG).unwrap(), 0);
    bm.set_field(0, u8t, 0, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, u8t, -1, Overflow::Wrap, BIG).unwrap(), 255);
    bm.set_field(0, u8t, 255, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, u8t, 1, Overflow::Sat, BIG).unwrap(), 255);
    bm.set_field(0, u8t, 0, Overflow::Fail, BIG).unwrap();
    assert_eq!(bm.incr_field(0, u8t, -1, Overflow::Sat, BIG).unwrap(), 0);
    bm.set_field(0, u8t, 255, Overflow::Fail, BIG).unwrap();
    assert_eq!(
        bm.set_field(0, u8t, 256, Overflow::Fail, BIG),
        Err(FieldError::Overflow)
    );
    bm.set_field(0, u8t, 0, Overflow::Fail, BIG).unwrap();
    assert_eq!(
        bm.set_field(0, u8t, -1, Overflow::Fail, BIG),
        Err(FieldError::Overflow)
    );
}

#[test]
fn test_i64_u64_extremes_and_i64_min_delta() {
    let mut bm = Bitmap::new();
    bm.set_field(1, FieldType::I64, i128::from(i64::MAX), Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(
        bm.get_field(1, FieldType::I64, BIG).unwrap(),
        i128::from(i64::MAX)
    );
    bm.set_field(1, FieldType::I64, i128::from(i64::MIN), Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(
        bm.get_field(1, FieldType::I64, BIG).unwrap(),
        i128::from(i64::MIN)
    );

    bm.set_field(0, FieldType::U64, i128::from(u64::MAX), Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(
        bm.get_field(0, FieldType::U64, BIG).unwrap(),
        i128::from(u64::MAX)
    );

    // increment by i64::MIN delta (edge case from issue)
    bm.set_field(0, FieldType::I64, 0, Overflow::Fail, BIG)
        .unwrap();
    let r = bm
        .incr_field(0, FieldType::I64, i128::from(i64::MIN), Overflow::Wrap, BIG)
        .unwrap();
    assert_eq!(r, i128::from(i64::MIN));

    // decr_field method exists and handles i64::MIN delta via saturating_neg
    bm.set_field(0, FieldType::I64, 0, Overflow::Fail, BIG)
        .unwrap();
    let r = bm
        .decr_field(0, FieldType::I64, i128::from(i64::MIN), Overflow::Sat, BIG)
        .unwrap();
    assert_eq!(r, i128::from(i64::MAX));
}

#[test]
fn test_invalid_widths_and_offset_overflow() {
    let mut bm = Bitmap::new();
    assert_eq!(FieldType::new(false, 0), Err(FieldError::InvalidWidth(0)));
    assert_eq!(FieldType::new(true, 65), Err(FieldError::InvalidWidth(65)));
    assert_eq!("u0".parse::<FieldType>(), Err(FieldError::InvalidWidth(0)));
    assert_eq!(
        "i65".parse::<FieldType>(),
        Err(FieldError::InvalidWidth(65))
    );

    // offset overflow / out of range
    assert_eq!(
        bm.get_field(usize::MAX, FieldType::U8, BIG),
        Err(FieldError::OffsetOutOfRange)
    );
    let end = MAX_FIELD_END_BITS as usize;
    assert_eq!(
        bm.set_field(end - 7, FieldType::U8, 1, Overflow::Wrap, BIG),
        Err(FieldError::OffsetOutOfRange)
    );
    assert!(bm.bytes.is_empty());
}

#[test]
fn test_read_past_end_returns_zero_write_grows_with_zero_padding() {
    let mut bm = Bitmap::new();
    assert_eq!(bm.get_field(1000, FieldType::U16, BIG).unwrap(), 0);
    assert!(bm.bytes.is_empty()); // read did not grow

    bm.set_field(10, FieldType::U8, 0x5A, Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(bm.bytes.len(), 3); // spans bits 10..18
    assert_eq!(bm.get_field(10, FieldType::U8, BIG).unwrap(), 0x5A);
    // bits before field are zero padding
    for i in 0..10 {
        assert!(!bit(&bm.bytes, i));
    }
}

#[test]
fn test_growth_respects_bitmap_size_limit_before_allocation() {
    let mut bm = Bitmap::new();
    let offset = (100 * 1024 * 1024usize) * 8; // MAX_BITMAP_BYTES * 8
    let err = bm
        .set_field(offset, FieldType::U8, 1, Overflow::Wrap, BIG)
        .unwrap_err();
    assert!(matches!(err, FieldError::BitmapTooLarge { .. }));
    assert!(bm.bytes.is_empty());
}

#[test]
fn test_random_reference_compare_get_set() {
    let mut state = 0xC0FFEE_u64;
    let mut bytes = vec![0u8; 64];
    for b in &mut bytes {
        *b = next(&mut state) as u8;
    }
    let bm = Bitmap {
        bytes: bytes.clone(),
        strategy: None,
    };

    for width in 1u8..=64 {
        for _ in 0..8 {
            let offset = (next(&mut state) % 200) as usize;
            let raw = reference(&bytes, offset, usize::from(width), false) & mask(width);
            let ty_u = FieldType::new(false, width).unwrap();
            let ty_i = FieldType::new(true, width).unwrap();
            assert_eq!(bm.get_field(offset, ty_u, BIG).unwrap(), i128::from(raw));
            assert_eq!(
                bm.get_field(offset, ty_i, BIG).unwrap(),
                sign_extend(raw, width)
            );
        }
    }
}

#[test]
fn test_bitfield_sequence_and_fail_does_not_mutate() {
    let mut bm = Bitmap::new();
    let u4 = FieldType::new(false, 4).unwrap();
    let out = bm
        .bitfield(
            &[
                FieldOp::Set {
                    ty: u4,
                    offset: FieldOffset::Bit(0),
                    value: 1,
                },
                FieldOp::IncrBy {
                    ty: u4,
                    offset: FieldOffset::Bit(0),
                    delta: 2,
                },
                FieldOp::Get {
                    ty: u4,
                    offset: FieldOffset::Bit(0),
                },
            ],
            BIG,
        )
        .unwrap();
    assert_eq!(out, vec![Some(0), Some(3), Some(3)]);

    // FAIL overflow returns None and leaves value unchanged
    let mut bm = Bitmap::new();
    let out = bitfield(
        &mut bm,
        &[
            FieldOp::Overflow(Overflow::Fail),
            FieldOp::Set {
                ty: FieldType::U8,
                offset: FieldOffset::Slot(0),
                value: 300,
            },
            FieldOp::Set {
                ty: FieldType::U8,
                offset: FieldOffset::Slot(1),
                value: 7,
            },
            FieldOp::Get {
                ty: FieldType::U8,
                offset: FieldOffset::Slot(1),
            },
        ],
        BIG,
    )
    .unwrap();
    assert_eq!(out, vec![None, Some(0), Some(7)]);
}

#[test]
fn test_works_for_compressed_and_adaptive_too() {
    let mut c = CompressedBitmap::new();
    let mut a = AdaptiveBitmap::new();
    c.set_field(100, FieldType::I16, -123, Overflow::Fail, BIG)
        .unwrap();
    a.set_field(100, FieldType::I16, -123, Overflow::Fail, BIG)
        .unwrap();
    assert_eq!(c.get_field(100, FieldType::I16, BIG).unwrap(), -123);
    assert_eq!(a.get_field(100, FieldType::I16, BIG).unwrap(), -123);
    assert_eq!(
        incr_field(&mut c, 100, FieldType::I16, 10, Overflow::Wrap, BIG).unwrap(),
        -113
    );
    assert_eq!(
        a.incr_field(100, FieldType::I16, 10, Overflow::Wrap, BIG)
            .unwrap(),
        -113
    );
    assert_eq!(
        decr_field(&mut c, 100, FieldType::I16, 10, Overflow::Wrap, BIG).unwrap(),
        -123
    );
    assert_eq!(
        a.decr_field(100, FieldType::I16, 10, Overflow::Wrap, BIG)
            .unwrap(),
        -123
    );
}
