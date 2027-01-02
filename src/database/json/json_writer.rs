//! JSON text writer (RFC 8259).

use std::fmt::Write;

use crate::database::json::json_base::{JsonNumber, JsonValue};

/// An array or object that is being written.
enum Container<'a> {
    Array(std::slice::Iter<'a, JsonValue>),
    Object(Box<dyn Iterator<Item = (&'a str, &'a JsonValue)> + 'a>),
}

/// Layout of the written text, as the `INDENT`, `NEWLINE` and `SPACE` arguments
/// of `JSON.GET`. The default is compact output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JsonFormat<'a> {
    /// Written once per nesting level at the start of a line.
    pub indent: &'a str,

    /// Written after `[`, `{` and `,`, and before `]` and `}`.
    pub newline: &'a str,

    /// Written after the `:` of an object member.
    pub space: &'a str,
}

impl<'a> Container<'a> {
    fn next(&mut self) -> Option<(Option<&'a str>, &'a JsonValue)> {
        match self {
            Self::Array(items) => items.next().map(|value| (None, value)),
            Self::Object(members) => members.next().map(|(key, value)| (Some(key), value)),
        }
    }

    const fn closing(&self) -> char {
        match self {
            Self::Array(_) => ']',
            Self::Object(_) => '}',
        }
    }
}

/// Writes `value` as compact JSON text.
#[must_use]
pub fn write(value: &JsonValue) -> String {
    write_formatted(value, &JsonFormat::default())
}

/// Writes `value` with the given layout. Empty arrays and objects are always
/// written as `[]` and `{}`.
#[must_use]
pub fn write_formatted(
    value: &JsonValue,
    format: &JsonFormat<'_>,
) -> String {
    let mut out = String::new();
    let mut open: Vec<(Container<'_>, bool)> = Vec::new();

    if let Some(container) = write_start(&mut out, value) {
        open.push((container, false));
    }

    while let Some((container, started)) = open.last_mut() {
        let Some((key, child)) = container.next() else {
            let closing = container.closing();
            let started = *started;

            open.pop();

            if started {
                write_line_break(&mut out, format, open.len());
            }

            out.push(closing);

            continue;
        };

        if *started {
            out.push(',');
        }

        *started = true;

        write_line_break(&mut out, format, open.len());

        if let Some(key) = key {
            write_string(&mut out, key);

            out.push(':');
            out.push_str(format.space);
        }

        if let Some(container) = write_start(&mut out, child) {
            open.push((container, false));
        }
    }

    out
}

fn write_start<'a>(
    out: &mut String,
    value: &'a JsonValue,
) -> Option<Container<'a>> {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Number(number) => write_number(out, *number),
        JsonValue::String(string) => write_string(out, string.as_str()),
        JsonValue::Array(array) => {
            out.push('[');

            return Some(Container::Array(array.iter()));
        }
        JsonValue::Object(object) => {
            out.push('{');

            return Some(Container::Object(Box::new(object.iter())));
        }
    }

    None
}

fn write_line_break(
    out: &mut String,
    format: &JsonFormat<'_>,
    level: usize,
) {
    out.push_str(format.newline);

    for _ in 0..level {
        out.push_str(format.indent);
    }
}

fn write_number(
    out: &mut String,
    number: JsonNumber,
) {
    let _ = match number {
        JsonNumber::Int(n) => write!(out, "{n}"),
        JsonNumber::Uint(n) => write!(out, "{n}"),
        JsonNumber::Float(n) => write!(out, "{:?}", n.get()),
    };
}

fn write_string(
    out: &mut String,
    string: &str,
) {
    out.push('"');

    let mut run = 0;

    for (index, byte) in string.bytes().enumerate() {
        let short = match byte {
            b'"' => "\\\"",
            b'\\' => "\\\\",
            0x08 => "\\b",
            b'\t' => "\\t",
            b'\n' => "\\n",
            0x0C => "\\f",
            b'\r' => "\\r",
            0x00..=0x1F => "",
            _ => continue,
        };

        out.push_str(&string[run..index]);

        run = index + 1;

        if short.is_empty() {
            let _ = write!(out, "\\u{byte:04x}");
        } else {
            out.push_str(short);
        }
    }

    out.push_str(&string[run..]);
    out.push('"');
}
