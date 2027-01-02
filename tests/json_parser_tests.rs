use proptest::prelude::*;
use serde_json::{Map, Value as Oracle};
use zumic::database::json::{
    json_base::{Json, JsonFloat, JsonNumber, JsonValue},
    json_error::JsonError,
    json_limits::JsonLimits,
    json_parser::{parse, MAX_NESTING},
};

fn parse_str(input: &str) -> Result<Json, JsonError> {
    parse(input.as_bytes(), &JsonLimits::DEFAULT)
}

fn root(input: &str) -> JsonValue {
    parse_str(input)
        .unwrap_or_else(|error| panic!("{input:?}: {error}"))
        .into_root()
}

fn float(value: f64) -> JsonNumber {
    JsonNumber::from_float(JsonFloat::new(value).unwrap())
}

fn position(input: &str) -> usize {
    match parse_str(input) {
        Err(JsonError::ParserError { position, .. }) => position,
        other => panic!("{input:?}: expected a parser error, got {other:?}"),
    }
}

/// Compares a parsed value with a `serde_json` value. With `exact`, floats
/// must have the same bits.
fn assert_same(
    ours: &JsonValue,
    theirs: &Oracle,
    exact: bool,
) {
    match theirs {
        Oracle::Null => assert!(ours.is_null()),
        Oracle::Bool(value) => assert_eq!(ours.as_bool(), Some(*value)),
        Oracle::Number(value) => {
            if let Some(value) = value.as_i64() {
                assert_eq!(ours.as_i64(), Some(value));
                assert!(ours.is_integer());
            } else if let Some(value) = value.as_u64() {
                assert_eq!(ours.as_u64(), Some(value));
                assert!(ours.is_integer());
            } else {
                let expected = value.as_f64().unwrap();
                let actual = ours.as_f64().unwrap();

                assert!(!ours.is_integer());

                if exact {
                    assert_eq!(actual.to_bits(), expected.to_bits(), "{actual}");
                } else {
                    // `serde_json` does not round floats correctly without its
                    // `float_roundtrip` feature.
                    let tolerance = expected.abs() * 1e-12 + f64::MIN_POSITIVE;

                    assert!((actual - expected).abs() <= tolerance, "{actual}");
                }
            }
        }
        Oracle::String(value) => assert_eq!(ours.as_str(), Some(value.as_str())),
        Oracle::Array(items) => {
            let array = ours.as_array().expect("array");

            assert_eq!(array.len(), items.len());

            for (ours, theirs) in array.iter().zip(items) {
                assert_same(ours, theirs, exact);
            }
        }
        Oracle::Object(members) => {
            let object = ours.as_object().expect("object");

            assert_eq!(object.len(), members.len());

            for (key, theirs) in members {
                assert_same(object.get(key).expect("key"), theirs, exact);
            }
        }
    }
}

#[test]
fn test_scalars_and_whitespace() {
    assert_eq!(root("null"), JsonValue::Null);
    assert_eq!(root(" \t\r\ntrue\n"), JsonValue::Bool(true));
    assert_eq!(root("false"), JsonValue::Bool(false));
    assert_eq!(root("\"\"").as_str(), Some(""));
    assert_eq!(root("\"ключ 🚀\"").as_str(), Some("ключ 🚀"));
}

#[test]
fn test_containers_keep_order() {
    let value = root(r#" { "b" : [ 1 , [ ] , { } ] , "a" : null } "#);
    let object = value.as_object().unwrap();

    assert_eq!(object.keys().collect::<Vec<_>>(), ["b", "a"]);
    assert_eq!(object.get("b").unwrap().as_array().unwrap().len(), 3);
}

#[test]
fn test_number_types() {
    let cases = [
        ("0", JsonNumber::from_i64(0)),
        ("-0", JsonNumber::from_i64(0)),
        ("9223372036854775807", JsonNumber::from_i64(i64::MAX)),
        ("-9223372036854775808", JsonNumber::from_i64(i64::MIN)),
        ("9223372036854775808", JsonNumber::from_u64(1 << 63)),
        ("18446744073709551615", JsonNumber::from_u64(u64::MAX)),
        ("18446744073709551616", float(18_446_744_073_709_551_616.0)),
        ("-9223372036854775809", float(-9_223_372_036_854_775_808.0)),
        ("1.0", float(1.0)),
        ("-0.0", float(-0.0)),
        ("1e2", float(100.0)),
        ("1E+2", float(100.0)),
        ("25e-2", float(0.25)),
        ("1e-400", float(0.0)),
    ];

    for (input, expected) in cases {
        assert_eq!(root(input), JsonValue::Number(expected), "{input}");
    }

    for input in ["1e400", "-1e400"] {
        assert_eq!(parse_str(input), Err(JsonError::NonFiniteNumber), "{input}");
    }
}

#[test]
fn test_escapes_and_surrogate_pairs() {
    assert_eq!(
        root(r#""\"\\\/\b\f\n\r\t""#).as_str(),
        Some("\"\\/\u{8}\u{C}\n\r\t")
    );
    assert_eq!(
        root(r#""a\u0041\u00e9\u0000z""#).as_str(),
        Some("aAé\u{0}z")
    );
    assert_eq!(root(r#""\uD83D\uDE80!""#).as_str(), Some("🚀!"));
    assert_eq!(root(r#""\udbff\udfff""#).as_str(), Some("\u{10FFFF}"));
}

#[test]
fn test_invalid_input_is_rejected() {
    let cases = [
        "",
        " ",
        "01",
        "-01",
        "1.",
        ".5",
        "+1",
        "-",
        "1e",
        "1e+",
        "0x1",
        "NaN",
        "Infinity",
        "-Infinity",
        "tru",
        "True",
        "nullx",
        "1 2",
        "[1] ]",
        "{} x",
        "/* c */ 1",
        "1 // c",
        "[1,]",
        "[,1]",
        "[1 2]",
        "[",
        "{\"a\":1,}",
        "{\"a\" 1}",
        "{\"a\":}",
        "{a:1}",
        "{1:1}",
        "{",
        "'a'",
        "\"a",
        "\"\\",
        "\"\\x\"",
        "\"\\u12\"",
        "\"\\u+123\"",
        "\"\\uD800\"",
        "\"\\uD800x\"",
        "\"\\uD800\\n\"",
        "\"\\uD800\\u0041\"",
        "\"\\uDC00\"",
        "\"a\nb\"",
        "\"\u{0}\"",
        "\u{FEFF}{}",
        "\u{C}1",
    ];

    for input in cases {
        assert!(parse_str(input).is_err(), "{input:?} was accepted");
    }
}

#[test]
fn test_error_position_is_a_byte_offset() {
    assert_eq!(position("[1, 01]"), 5);
    assert_eq!(position("[\"ключ\" x]"), 12);
    assert_eq!(position("{\"a\":1,}"), 7);
    assert_eq!(position("\"ab\\q\""), 4);
    assert_eq!(position("\"ab\\uDC00\""), 3);
    assert_eq!(position("[1"), 2);
}

#[test]
fn test_invalid_utf8() {
    for input in [&b"\"\xff\""[..], b"\xc0\xaf", b"\"\xed\xa0\x80\""] {
        assert_eq!(
            parse(input, &JsonLimits::DEFAULT),
            Err(JsonError::InvalidUtf8)
        );
    }
}

#[test]
fn test_duplicate_keys() {
    let value = root(r#"{"a":1,"b":2,"\u0061":3}"#);
    let object = value.as_object().unwrap();

    assert_eq!(object.keys().collect::<Vec<_>>(), ["a", "b"]);
    assert_eq!(object.get("a").unwrap().as_i64(), Some(3));
}

#[test]
fn test_many_keys() {
    let members: Vec<_> = (0..100_000).map(|i| format!("\"k{i}\":{i}")).collect();
    let value = root(&format!("{{{}}}", members.join(",")));

    assert_eq!(value.as_object().unwrap().len(), 100_000);
}

#[test]
fn test_size_limit() {
    let limits = JsonLimits {
        max_depth: 128,
        max_document_bytes: 4,
    };

    assert!(parse(b"true", &limits).is_ok());
    assert_eq!(parse(b"false", &limits), Err(JsonError::SizeLimitExceeded));
}

#[test]
fn test_depth_limit() {
    let nested = |depth: usize| format!("{}{}", "[".repeat(depth), "]".repeat(depth));

    assert_eq!(parse_str(&nested(128)).unwrap().depth(), 128);
    assert_eq!(parse_str(&nested(129)), Err(JsonError::DepthLimitExceeded));
    assert_eq!(
        parse_str(&"{\"a\":".repeat(100_000)),
        Err(JsonError::DepthLimitExceeded)
    );

    // A limit above the hard cap must not allow a stack overflow.
    let limits = JsonLimits {
        max_depth: usize::MAX,
        ..JsonLimits::DEFAULT
    };
    let document = parse(nested(MAX_NESTING).as_bytes(), &limits).unwrap();

    assert_eq!(document.clone(), document);
    assert_eq!(
        parse(&b"[".repeat(1_000_000), &limits),
        Err(JsonError::DepthLimitExceeded)
    );
}

/// Runs <https://github.com/nst/JSONTestSuite>:
///
/// ```text
/// JSON_TEST_SUITE=/path/to/JSONTestSuite/test_parsing \
///     cargo test --test json_parser_tests -- --ignored
/// ```
#[test]
#[ignore = "needs a JSONTestSuite checkout"]
fn test_json_test_suite() {
    let directory = std::env::var("JSON_TEST_SUITE").expect("JSON_TEST_SUITE is not set");
    let mut checked = 0;
    let mut failures = Vec::new();

    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let result = parse(&std::fs::read(&path).unwrap(), &JsonLimits::DEFAULT);

        // `i_` files may be accepted or rejected.
        if (name.starts_with("y_") && result.is_err()) || (name.starts_with("n_") && result.is_ok())
        {
            failures.push(name);
        }

        checked += 1;
    }

    assert!(checked > 300, "only {checked} files");
    assert!(failures.is_empty(), "{failures:#?}");
}

fn oracle_value() -> impl Strategy<Value = Oracle> {
    let leaf = prop_oneof![
        Just(Oracle::Null),
        any::<bool>().prop_map(Oracle::from),
        any::<i64>().prop_map(Oracle::from),
        any::<u64>().prop_map(Oracle::from),
        any::<f64>().prop_map(Oracle::from),
        any::<String>().prop_map(Oracle::from),
    ];

    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(Oracle::Array),
            prop::collection::vec((any::<String>(), inner), 0..8)
                .prop_map(|pairs| Oracle::Object(pairs.into_iter().collect::<Map<_, _>>())),
        ]
    })
}

proptest! {
    #[test]
    fn prop_agrees_with_serde_json_on_documents(value in oracle_value(), pretty: bool) {
        let text = if pretty {
            serde_json::to_string_pretty(&value).unwrap()
        } else {
            serde_json::to_string(&value).unwrap()
        };
        // The writer prints the shortest text that reads back to the same
        // number, so the generated value is the exact expectation.
        assert_same(&root(&text), &value, true);
    }

    #[test]
    fn prop_accepts_the_same_text_as_serde_json(
        text in r#"[\[\]{}",:0-9eE+\-.\\/utrfalsnDdC8 \n]{0,24}"#
    ) {
        let theirs = serde_json::from_str::<Oracle>(&text);
        let ours = parse_str(&text);

        prop_assert_eq!(ours.is_ok(), theirs.is_ok(), "{:?}", text);

        if let (Ok(ours), Ok(theirs)) = (ours, theirs) {
            assert_same(ours.root(), &theirs, false);
        }
    }

    #[test]
    fn prop_never_panics_on_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..256)) {
        let _ = parse(&bytes, &JsonLimits::DEFAULT);
    }
}
