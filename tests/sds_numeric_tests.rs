//! Integration tests for numeric conversions on [`Sds`].

use zumic::{database::SdsNumericError, Sds};

#[test]
fn test_from_i64_roundtrip_boundaries() {
    for n in [0i64, 1, -1, 42, -42, 1_000, -1_000, i64::MAX, i64::MIN] {
        let sds = Sds::from_i64(n);

        assert_eq!(sds.as_str().unwrap(), n.to_string());
        assert_eq!(sds.to_i64(), Ok(n), "roundtrip failed for {n}");
    }
}

#[test]
fn test_from_u64_roundtrip_boundaries() {
    for n in [0u64, 1, 42, 255, 65_535, u64::MAX] {
        let sds = Sds::from_u64(n);

        assert_eq!(sds.as_str().unwrap(), n.to_string());
        assert_eq!(sds.to_u64(), Ok(n), "roundtrip failed for {n}");
    }
}

#[test]
fn test_integer_parsing_accepts_optional_sign_and_leading_zeroes() {
    assert_eq!(Sds::from_str("+42").to_i64(), Ok(42));
    assert_eq!(Sds::from_str("-42").to_i64(), Ok(-42));
    assert_eq!(Sds::from_str("007").to_i64(), Ok(7));
    assert_eq!(Sds::from_str("+0").to_u64(), Ok(0));
    assert_eq!(Sds::from_str("00123").to_u64(), Ok(123));
}

#[test]
fn test_integer_parsing_rejects_malformed_input() {
    for input in [
        "abc", "1.5", "1e10", " 1", "1 ", "-", "+", "1-2", "1_000", "0x10",
    ] {
        assert_eq!(
            Sds::from_str(input).to_i64(),
            Err(SdsNumericError::InvalidInteger),
            "to_i64 accepted {input:?}"
        );
    }

    for input in ["-1", "-0", "1.5", " 1", "1 ", "abc", "0x10"] {
        assert!(
            matches!(
                Sds::from_str(input).to_u64(),
                Err(SdsNumericError::InvalidInteger)
            ),
            "to_u64 accepted {input:?}"
        );
    }
}

#[test]
fn test_integer_parsing_reports_overflow() {
    assert_eq!(
        Sds::from_str("9223372036854775808").to_i64(),
        Err(SdsNumericError::Overflow)
    );
    assert_eq!(
        Sds::from_str("-9223372036854775809").to_i64(),
        Err(SdsNumericError::Overflow)
    );
    assert_eq!(
        Sds::from_str("18446744073709551616").to_u64(),
        Err(SdsNumericError::Overflow)
    );
}

#[test]
fn test_empty_and_invalid_utf8_are_reported() {
    assert_eq!(Sds::default().to_i64(), Err(SdsNumericError::Empty));
    assert_eq!(Sds::default().to_u64(), Err(SdsNumericError::Empty));
    assert_eq!(Sds::default().to_f64(), Err(SdsNumericError::Empty));

    let invalid = Sds::from_vec(vec![0xFF, 0xFE]);
    assert_eq!(invalid.to_i64(), Err(SdsNumericError::InvalidUtf8));
    assert_eq!(invalid.to_u64(), Err(SdsNumericError::InvalidUtf8));
}

#[test]
fn test_from_f64_preserves_common_values() {
    assert_eq!(Sds::from_f64(0.0).as_str().unwrap(), "0");
    assert_eq!(Sds::from_f64(-0.0).as_str().unwrap(), "-0");
    assert_eq!(Sds::from_f64(1.0).as_str().unwrap(), "1");
    assert_eq!(Sds::from_f64(-1.0).as_str().unwrap(), "-1");
    assert_eq!(Sds::from_f64(3.15).as_str().unwrap(), "3.15");
    assert_eq!(Sds::from_f64(-0.5).as_str().unwrap(), "-0.5");
}

#[test]
fn test_from_f64_extremes_do_not_panic_and_roundtrip() {
    let values = [
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        1e300,
        -1e300,
        1e-300,
        -1e-300,
        5e-324,
    ];

    for n in values {
        let sds = Sds::from_f64(n);

        assert!(!sds.as_slice().is_empty(), "empty output for {n:e}");

        let back = sds
            .to_f64()
            .unwrap_or_else(|e| panic!("failed to parse {n:e}: {e}"));

        assert_eq!(back.to_bits(), n.to_bits(), "roundtrip failed for {n:e}");
    }
}

#[test]
fn test_from_f64_special_values() {
    assert_eq!(Sds::from_f64(f64::INFINITY).as_str().unwrap(), "inf");
    assert_eq!(Sds::from_f64(f64::NEG_INFINITY).as_str().unwrap(), "-inf");
    assert_eq!(Sds::from_f64(f64::NAN).as_str().unwrap(), "NaN");
}

#[test]
fn test_is_integer_matches_parser_acceptance() {
    for input in [
        "0",
        "1",
        "-1",
        "+1",
        "42",
        "-42",
        "007",
        "9223372036854775807",
    ] {
        let sds = Sds::from_str(input);

        assert!(sds.is_integer(), "expected is_integer for {input:?}");
        assert!(
            sds.to_i64().is_ok(),
            "expected to_i64 success for {input:?}"
        );
    }

    for input in ["", "-", "+", "1.5", "1e10", " 1", "1 ", "abc", "1-2"] {
        let sds = Sds::from_str(input);

        assert!(!sds.is_integer(), "expected !is_integer for {input:?}");
    }
}
