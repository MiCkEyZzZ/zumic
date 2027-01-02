//! JSON text parser (RFC 8259).

use std::borrow::Cow;

use crate::database::json::{
    json_base::{Json, JsonArray, JsonNumber, JsonObject, JsonString, JsonValue},
    json_error::JsonError,
    json_limits::JsonLimits,
};

/// Hard cap on nesting, applied even if [`JsonLimits::max_depth`] is larger.
///
/// The parser, and `Drop`, `Clone` and `PartialEq` of the result, recurse once
/// per level, so an unbounded depth would overflow the stack.
pub const MAX_NESTING: usize = 512;

/// Parser one JSON document.
///
/// # Errors
///
/// - [`JsonError::SizeLimitExceeded`] if the input is longer than
///   [`JsonLimits::max_document_bytes`].
/// - [`JsonError::InvalidUtf8`] if the input is not UTF-8.
/// - [`JsonError::DepthLimitExceeded`] if containers are nested deeper than
///   [`JsonLimits::max_depth`] or [`MAX_NESTING`].
/// - [`JsonError::NonFiniteNumber`] if a number overflows `f64`.
/// - [`JsonError::ParserError`] for any other malformed input.
pub fn parse(
    input: &[u8],
    limits: &JsonLimits,
) -> Result<Json, JsonError> {
    limits.check_size(input.len())?;

    let text = std::str::from_utf8(input).map_err(|_| JsonError::InvalidUtf8)?;
    let mut parser = Parser {
        text,
        position: 0,
        max_depth: limits.max_depth.min(MAX_NESTING),
    };

    parser.skip_whitespace();

    let root = parser.value(0)?;

    parser.skip_whitespace();

    if parser.peek().is_some() {
        return Err(parser.error("unexpected characters after the value"));
    }

    Ok(Json::new(root))
}

/// Cursor over valid UTF-8. `position` is a byte offset and only ever stops on
/// a character boundary when `text` is sliced.
struct Parser<'a> {
    text: &'a str,
    position: usize,
    max_depth: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.position).copied()
    }

    fn eat(
        &mut self,
        byte: u8,
    ) -> bool {
        let found = self.peek() == Some(byte);

        if found {
            self.position += 1;
        }

        found
    }

    const fn error(
        &self,
        message: &'static str,
    ) -> JsonError {
        JsonError::ParserError {
            position: self.position,
            message,
        }
    }

    fn skip_whitespace(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.position += 1;
        }
    }

    fn value(
        &mut self,
        depth: usize,
    ) -> Result<JsonValue, JsonError> {
        match self.peek() {
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => {
                let string = self.string()?;

                Ok(JsonValue::String(JsonString::new(&string)))
            }
            Some(b'-' | b'0'..=b'9') => self.number().map(JsonValue::Number),
            Some(b'n') => self.literal("null", JsonValue::Null),
            Some(b't') => self.literal("true", JsonValue::Bool(true)),
            Some(b'f') => self.literal("false", JsonValue::Bool(false)),
            Some(_) => Err(self.error("expected a value")),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn open(
        &mut self,
        depth: usize,
    ) -> Result<usize, JsonError> {
        if depth >= self.max_depth {
            return Err(JsonError::DepthLimitExceeded);
        }

        self.position += 1;
        self.skip_whitespace();

        Ok(depth + 1)
    }

    fn escape(&mut self) -> Result<char, JsonError> {
        let start = self.position;

        self.position += 1;

        let character = match self.peek() {
            Some(b'"') => '"',
            Some(b'\\') => '\\',
            Some(b'/') => '/',
            Some(b'b') => '\u{8}',
            Some(b'f') => '\u{C}',
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'u') => {
                self.position += 1;

                return self.unicode_escape(start);
            }
            _ => return Err(self.error("invalid escape")),
        };

        self.position += 1;

        Ok(character)
    }

    fn unicode_escape(
        &mut self,
        start: usize,
    ) -> Result<char, JsonError> {
        let long_surrogate = JsonError::ParserError {
            position: start,
            message: "lone surrogate",
        };
        let mut code = self.hex4()?;

        if (0xD800..=0xDBFF).contains(&code) {
            if !(self.eat(b'\\') && self.eat(b'u')) {
                return Err(long_surrogate);
            }

            let low = self.hex4()?;

            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(long_surrogate);
            }

            code = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
        }

        char::from_u32(code).ok_or(long_surrogate)
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let mut code = 0;

        for _ in 0..4 {
            let digit = self
                .peek()
                .and_then(|byte| char::from(byte).to_digit(16))
                .ok_or_else(|| self.error("expected four hex digits"))?;

            code = code * 16 + digit;

            self.position += 1;
        }

        Ok(code)
    }

    fn digits(&mut self) -> Result<(), JsonError> {
        let start = self.position;

        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.position += 1;
        }

        if self.position == start {
            return Err(self.error("expected a digit"));
        }

        Ok(())
    }

    fn literal(
        &mut self,
        word: &str,
        value: JsonValue,
    ) -> Result<JsonValue, JsonError> {
        if !self.text.as_bytes()[self.position..].starts_with(word.as_bytes()) {
            return Err(self.error("invalid literal"));
        }

        self.position += word.len();

        Ok(value)
    }

    fn array(
        &mut self,
        depth: usize,
    ) -> Result<JsonValue, JsonError> {
        let depth = self.open(depth)?;
        let mut array = JsonArray::new();

        if self.eat(b']') {
            return Ok(JsonValue::Array(array));
        }

        loop {
            array.push(self.value(depth)?);

            self.skip_whitespace();

            if self.eat(b']') {
                return Ok(JsonValue::Array(array));
            }

            if !self.eat(b',') {
                return Err(self.error("expected ',' or ']'"));
            }

            self.skip_whitespace();
        }
    }

    fn object(
        &mut self,
        depth: usize,
    ) -> Result<JsonValue, JsonError> {
        let depth = self.open(depth)?;
        let mut pairs: Vec<(Cow<'a, str>, JsonValue)> = Vec::new();

        if self.eat(b'}') {
            return Ok(JsonValue::Object(JsonObject::new()));
        }

        loop {
            if self.peek() != Some(b'"') {
                return Err(self.error("expected a string key"));
            }

            let key = self.string()?;

            self.skip_whitespace();

            if !self.eat(b':') {
                return Err(self.error("expected ':'"));
            }

            self.skip_whitespace();

            pairs.push((key, self.value(depth)?));

            self.skip_whitespace();

            if self.eat(b'}') {
                return Ok(JsonValue::Object(JsonObject::from_pairs(pairs)));
            }

            if !self.eat(b',') {
                return Err(self.error("expected ',' or '}'"));
            }

            self.skip_whitespace();
        }
    }

    fn string(&mut self) -> Result<Cow<'a, str>, JsonError> {
        self.position += 1;

        let text = self.text;
        let mut decoded = String::new();
        let mut run = self.position;

        loop {
            match self.peek() {
                None => return Err(self.error("unterminated string")),
                Some(b'"') => {
                    let tail = &text[run..self.position];

                    self.position += 1;

                    if decoded.is_empty() {
                        return Ok(Cow::Borrowed(tail));
                    }

                    decoded.push_str(tail);

                    return Ok(Cow::Owned(decoded));
                }
                Some(b'\\') => {
                    decoded.push_str(&text[run..self.position]);
                    decoded.push(self.escape()?);

                    run = self.position;
                }
                Some(0x00..=0x1F) => return Err(self.error("control character in a string")),
                Some(_) => self.position += 1,
            }
        }
    }

    fn number(&mut self) -> Result<JsonNumber, JsonError> {
        let start = self.position;
        let mut integer = true;

        self.eat(b'-');

        if self.eat(b'0') {
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.error("leading zero in a number"));
            }
        } else {
            self.digits()?;
        }

        if self.eat(b'.') {
            integer = false;

            self.digits()?;
        }

        if self.eat(b'e') || self.eat(b'E') {
            integer = false;

            if !self.eat(b'+') {
                self.eat(b'-');
            }

            self.digits()?;
        }

        let literal = &self.text[start..self.position];

        if integer {
            if let Ok(value) = literal.parse::<i64>() {
                return Ok(JsonNumber::from_i64(value));
            }

            if let Ok(value) = literal.parse::<u64>() {
                return Ok(JsonNumber::from_u64(value));
            }
        }

        let value = literal
            .parse::<f64>()
            .map_err(|_| self.error("invalid number"))?;

        JsonNumber::try_from(value)
    }
}
