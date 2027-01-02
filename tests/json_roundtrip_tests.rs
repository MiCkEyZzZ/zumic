use proptest::{num::f64 as float, prelude::*};
use zumic::database::json::{
    json_base::{JsonArray, JsonFloat, JsonNumber, JsonObject, JsonString, JsonValue},
    json_limits::JsonLimits,
    json_parser::parse,
    json_writer::{write, write_formatted, JsonFormat},
};

const PRETTY: JsonFormat<'static> = JsonFormat {
    indent: "  ",
    newline: "\n",
    space: " ",
};

fn read(text: &str) -> JsonValue {
    parse(text.as_bytes(), &JsonLimits::DEFAULT)
        .unwrap_or_else(|error| panic!("{text:?}: {error}"))
        .into_root()
}

fn float_value(value: f64) -> JsonValue {
    JsonValue::Number(JsonNumber::from_float(JsonFloat::new(value).unwrap()))
}

#[test]
fn test_compact_output() {
    let text = r#"{"b":[null,true,false,-1,1.5,"x",[],{}],"a":{"c":1}}"#;

    assert_eq!(write(&read(text)), text);
}

#[test]
fn test_formatted_output() {
    let value = read(r#"{"a":1,"b":[2,[]],"c":{}}"#);
    let expected = "{\n  \"a\": 1,\n  \"b\": [\n    2,\n    []\n  ],\n  \"c\": {}\n}";

    assert_eq!(write_formatted(&value, &PRETTY), expected);
}

#[test]
fn test_each_format_string_is_independent() {
    let value = read(r#"{"a":[1]}"#);
    let only = |indent, newline, space| {
        write_formatted(
            &value,
            &JsonFormat {
                indent,
                newline,
                space,
            },
        )
    };

    assert_eq!(only("\t", "", ""), "{\t\"a\":[\t\t1\t]}");
    assert_eq!(only("", "\n", ""), "{\n\"a\":[\n1\n]\n}");
    assert_eq!(only("", "", " "), "{\"a\": [1]}");
}

#[test]
fn test_escaping() {
    let value = JsonValue::from("\"\\/\u{0}\u{8}\t\n\u{B}\u{C}\r\u{1F}\u{7F}ключ🚀");
    let expected = "\"\\\"\\\\/\\u0000\\b\\t\\n\\u000b\\f\\r\\u001f\u{7F}ключ🚀\"";

    assert_eq!(write(&value), expected);
    assert_eq!(read(expected), value);
}

#[test]
fn test_keys_are_escaped() {
    let text = r#"{"a\"\n":1}"#;

    assert_eq!(write(&read(text)), text);
}

#[test]
fn test_from_u64_is_canonical() {
    let value = JsonValue::from(1_u64);

    assert_eq!(value, JsonValue::from(1_i64));
    assert_eq!(read(&write(&value)), value);
    assert!(JsonNumber::from_u64(i64::MAX as u64).is_signed());
    assert!(JsonNumber::from_u64(i64::MAX as u64 + 1).is_unsigned());
}

#[test]
fn test_numbers_keep_their_type() {
    let cases = [
        (JsonValue::from(1_i64), "1"),
        (JsonValue::from(i64::MIN), "-9223372036854775808"),
        (JsonValue::from(u64::MAX), "18446744073709551615"),
        (float_value(1.0), "1.0"),
        (float_value(-0.0), "-0.0"),
        (float_value(1e300), "1e300"),
        (float_value(5e-324), "5e-324"),
    ];

    for (value, expected) in cases {
        assert_eq!(write(&value), expected);
        assert_eq!(read(expected), value, "{expected}");
    }
}

#[test]
fn test_extreme_floats_keep_their_bits() {
    for value in [
        -0.0,
        1e300,
        -1e300,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        f64::EPSILON,
        5e-324,
        -2.225e-308,
    ] {
        let back = read(&write(&float_value(value)));

        assert!(back.is_float(), "{value:e}");
        assert_eq!(
            back.as_f64().unwrap().to_bits(),
            value.to_bits(),
            "{value:e}"
        );
    }
}

#[test]
fn test_deep_value_does_not_overflow_the_stack() {
    const DEPTH: usize = 100_000;

    let mut value = JsonValue::Null;

    for _ in 0..DEPTH {
        let mut array = JsonArray::new();

        array.push(value);
        value = JsonValue::Array(array);
    }

    assert_eq!(write(&value).len(), 2 * DEPTH + 4);

    // Dropping the whole tree at once would recurse: take it apart.
    while let Some(array) = value.into_array() {
        value = array.into_vec().pop().unwrap_or_default();
    }
}

/// Values in the canonical form the parser produces.
fn json_value() -> impl Strategy<Value = JsonValue> {
    let floats = float::NORMAL | float::SUBNORMAL | float::ZERO | float::POSITIVE | float::NEGATIVE;
    let leaf = prop_oneof![
        Just(JsonValue::Null),
        any::<bool>().prop_map(JsonValue::from),
        any::<i64>().prop_map(JsonValue::from),
        any::<u64>().prop_map(JsonValue::from),
        floats.prop_map(float_value),
        prop_oneof![Just(-0.0), Just(1e300), Just(5e-324)].prop_map(float_value),
        any::<String>().prop_map(|s| JsonValue::String(JsonString::from(s))),
    ];

    leaf.prop_recursive(5, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..8).prop_map(|items| {
                let mut array = JsonArray::new();

                for item in items {
                    array.push(item);
                }

                JsonValue::Array(array)
            }),
            prop::collection::vec((any::<String>(), inner), 0..8)
                .prop_map(|pairs| JsonValue::Object(JsonObject::from_pairs(pairs))),
        ]
    })
}

proptest! {
    #[test]
    fn prop_parse_of_written_text_is_the_same_value(value in json_value()) {
        let text = write(&value);
        let back = read(&text);

        prop_assert_eq!(&back, &value);
        // `==` ignores member order and the sign of zero; the text does not.
        prop_assert_eq!(write(&back), text);
    }

    #[test]
    fn prop_formatted_text_reads_back(
        value in json_value(),
        indent in "[ \t]{0,3}",
        newline in "[\r\n]{0,2}",
        space in "[ \t\r\n]{0,2}",
    ) {
        let format = JsonFormat {
            indent: &indent,
            newline: &newline,
            space: &space,
        };
        let text = write_formatted(&value, &format);

        prop_assert_eq!(write(&read(&text)), write(&value));
    }

    #[test]
    fn prop_output_is_accepted_by_serde_json(value in json_value()) {
        prop_assert!(serde_json::from_str::<serde_json::Value>(&write(&value)).is_ok());
    }
}
