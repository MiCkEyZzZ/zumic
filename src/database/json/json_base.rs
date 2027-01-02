//! Core JSON document implementation.
//!
//! `Serialize`/`Deserialize` use the self-describing representation: a value is
//! encoded as a plain JSON value, not as a tagged enum.
//! This supports self-describing formats (`serde_json`, `serde_cbor`,
//! `rmp_serde`). `bincode` has no round-trip (`serialize` may succeed,
//! `deserialize_any` fails); for `bincode`, use a separate tagged wrapper.

use std::{collections::HashMap, fmt, hash::Hash};

use serde::{
    de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor},
    ser::{SerializeMap, SerializeSeq},
    Deserialize, Serialize,
};

use crate::{
    database::json::{json_error::JsonError, json_limits::JsonLimits},
    Sds,
};

const MAX_PREALLOC: usize = 1024;

/// A JSON value: null, boolean, number, string, array, or object.
///
/// Numbers are finite, strings are valid UTF-8, and object keys are unique.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum JsonValue {
    /// The JSON `null` value.
    #[default]
    Null,

    /// A boolean value.
    Bool(bool),

    /// A numeric value.
    Number(JsonNumber),

    /// A UTF-8 string value.
    String(JsonString),

    /// An ordered sequence of JSON values.
    Array(JsonArray),

    /// An object containing unique string keys.
    Object(JsonObject),
}

/// A canonical JSON number: a signed integer, unsigned integer, or finite
/// float.
///
/// The internal representation is private so non-canonical values such as
/// `Uint(1)` cannot be constructed; use [`Self::from_i64`],
/// [`Self::from_u64`], [`Self::from_float`] or [`TryFrom<f64>`](TryFrom)
/// instead. Non-negative integers that fit in `i64` are always `Int`; larger
/// integers up to `u64::MAX` are `Uint`; fractional or out-of-range numbers are
/// `Float`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct JsonNumber(Repr);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Repr {
    Int(i64),
    Uint(u64),
    Float(JsonFloat),
}

/// A finite 64-bit floating-point number.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonFloat(f64);

/// A valid UTF-8 JSON string.
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct JsonString(Sds);

/// A dynamically sized sequence of JSON values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JsonArray {
    entries: Vec<JsonValue>,
}

/// A JSON object with unique string keys in insertion order.
///
/// Lookups, insertions and removals scan the entries linearly; use
/// [`JsonObject::from_pairs`] to build a large object in O(n) time.
#[derive(Debug, Clone, Default)]
pub struct JsonObject {
    entries: Vec<(JsonString, JsonValue)>,
}

/// An owned JSON document consisting of a root [`JsonValue`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Json {
    root: JsonValue,
}

#[derive(Clone, Copy)]
struct JsonSeed {
    depth: usize,
}

impl JsonValue {
    /// Returns the type name as reported by `JSON.TYPE`.
    #[must_use]
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Bool(_) => "boolean",
            Self::Number(_) => "number",
            Self::String(_) => "string",
            Self::Array(_) => "array",
            Self::Object(_) => "object",
        }
    }

    /// Returns `true` if the value is `null`.
    #[must_use]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    /// Returns `true` if the value is a boolean.
    #[must_use]
    pub const fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    /// Returns `true` if the value is a number.
    #[must_use]
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Number(_))
    }

    /// Returns `true` if the value is stored as an integer (`Int` or `Uint`).
    #[must_use]
    pub const fn is_integer(&self) -> bool {
        matches!(self, Self::Number(number) if number.is_integer())
    }

    /// Returns `true` if the value is stored as a floating-point number.
    #[must_use]
    pub const fn is_float(&self) -> bool {
        matches!(self, Self::Number(number) if number.is_float())
    }

    /// Returns `true` if the value is a string.
    #[must_use]
    pub const fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    /// Returns `true` if the value is an array.
    #[must_use]
    pub const fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    /// Returns `true` if the value is an object.
    #[must_use]
    pub const fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    /// Returns the boolean value, or `None` if this is not a boolean.
    #[must_use]
    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the number, or `None` if this is not a number.
    #[must_use]
    pub const fn as_number(&self) -> Option<JsonNumber> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    /// Returns the number as `i64` if it can be represented exactly.
    ///
    /// Returns `None` if the value is not a number, is fractional, or is out of
    /// `i64` range.
    #[must_use]
    pub fn as_i64(&self) -> Option<i64> {
        self.as_number()?.as_i64()
    }

    /// Returns the number as `u64` if it can be represented exactly.
    ///
    /// Returns `None` if the value is not a number, is negative, is fractional,
    /// or is out of `u64` range.
    #[must_use]
    pub fn as_u64(&self) -> Option<u64> {
        self.as_number()?.as_u64()
    }

    /// Returns the number as `f64`, or `None` if this is not a number.
    ///
    /// Integers larger than 2^53 may lose precision.
    #[must_use]
    pub fn as_f64(&self) -> Option<f64> {
        Some(self.as_number()?.as_f64())
    }

    /// Returns the string as `&str`, or `None` if this is not a string.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value.as_str()),
            _ => None,
        }
    }

    /// Returns a reference to the array, or `None` if this is not an array.
    #[must_use]
    pub const fn as_array(&self) -> Option<&JsonArray> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }

    /// Returns a mutable reference to the array, or `None` if this is not an
    /// array.
    pub const fn as_array_mut(&mut self) -> Option<&mut JsonArray> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }

    /// Returns a reference to the object, or `None` if this is not an object.
    #[must_use]
    pub const fn as_object(&self) -> Option<&JsonObject> {
        match self {
            Self::Object(value) => Some(value),
            _ => None,
        }
    }

    /// Returns a mutable reference to the object, or `None` if this is not an
    /// object.
    pub const fn as_object_mut(&mut self) -> Option<&mut JsonObject> {
        match self {
            Self::Object(value) => Some(value),
            _ => None,
        }
    }

    /// Consumes the value and returns the array, or `None` if this is not an
    /// array.
    #[must_use]
    pub fn into_array(self) -> Option<JsonArray> {
        match self {
            Self::Array(value) => Some(value),
            _ => None,
        }
    }

    /// Consumes the value and returns the object, or `None` if this is not an
    /// object.
    #[must_use]
    pub fn into_object(self) -> Option<JsonObject> {
        match self {
            Self::Object(value) => Some(value),
            _ => None,
        }
    }

    /// Returns the maximum nesting depth of arrays and objects.
    ///
    /// Scalars have depth 0; an empty array or object has depth 1.
    /// Traversal is iterative, so deeply nested values cannot overflow the
    /// stack.
    #[must_use]
    pub fn depth(&self) -> usize {
        let mut max_depth = 0usize;
        let mut stack = vec![(self, 0usize)];

        while let Some((value, parent_depth)) = stack.pop() {
            match value {
                Self::Array(array) => {
                    let depth = parent_depth.saturating_add(1);
                    max_depth = max_depth.max(depth);

                    for child in array {
                        stack.push((child, depth));
                    }
                }

                Self::Object(object) => {
                    let depth = parent_depth.saturating_add(1);
                    max_depth = max_depth.max(depth);

                    for child in object.values() {
                        stack.push((child, depth));
                    }
                }

                _ => {}
            }
        }

        max_depth
    }
}

impl JsonNumber {
    const I64_UPPER_EXCLUSIVE: f64 = 9_223_372_036_854_775_808.0;
    const U64_UPPER_EXCLUSIVE: f64 = 18_446_744_073_709_551_616.0;

    /// Creates a signed integer number.
    #[must_use]
    pub const fn from_i64(value: i64) -> Self {
        Self(Repr::Int(value))
    }

    /// Creates a canonical unsigned integer number: values that fit in `i64`
    /// become `Int`, larger values become `Uint`.
    #[must_use]
    pub const fn from_u64(value: u64) -> Self {
        if value <= i64::MAX as u64 {
            // SAFETY: value is within `i64::MAX`, so the cast cannot wrap.
            #[allow(clippy::cast_possible_wrap)]
            Self(Repr::Int(value as i64))
        } else {
            Self(Repr::Uint(value))
        }
    }

    /// Creates a finite floating-point number.
    #[must_use]
    pub const fn from_float(value: JsonFloat) -> Self {
        Self(Repr::Float(value))
    }

    /// Returns the internal representation for crate-internal formatting.
    #[must_use]
    pub(crate) const fn repr(self) -> Repr {
        self.0
    }

    /// Converts the number to `i64` if it can be represented exactly.
    ///
    /// For floats, only integral values within the `i64` range are accepted.
    #[must_use]
    pub fn as_i64(self) -> Option<i64> {
        match self.0 {
            Repr::Int(n) => Some(n),
            Repr::Uint(n) => i64::try_from(n).ok(),
            Repr::Float(f) => {
                let value = f.get();

                if value.fract() != 0.0
                    || !(i64::MIN as f64..Self::I64_UPPER_EXCLUSIVE).contains(&value)
                {
                    return None;
                }

                Some(value as i64)
            }
        }
    }

    /// Converts the number to `u64` if it can be represented exactly.
    ///
    /// For floats, only non-negative integral values within the `u64` range are
    /// accepted.
    #[must_use]
    pub fn as_u64(self) -> Option<u64> {
        match self.0 {
            Repr::Int(n) => u64::try_from(n).ok(),
            Repr::Uint(n) => Some(n),
            Repr::Float(f) => {
                let value = f.get();

                if !value.is_finite()
                    || value.fract() != 0.0
                    || !(0.0..Self::U64_UPPER_EXCLUSIVE).contains(&value)
                {
                    return None;
                }

                // SAFETY: value is non-negative, integer and less than 2^64.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                Some(value as u64)
            }
        }
    }

    /// Converts the number to `f64`.
    ///
    /// Integers larger than 2^53 may lose precision.
    #[must_use]
    pub const fn as_f64(self) -> f64 {
        match self.0 {
            Repr::Int(n) => n as f64,
            Repr::Uint(n) => n as f64,
            Repr::Float(f) => f.get(),
        }
    }

    /// Returns `true` if the number is stored as an integer (`Int` or `Uint`).
    ///
    /// A float with an integral value, such as `1.0`, is not considered an
    /// integer here.
    #[must_use]
    pub const fn is_integer(self) -> bool {
        matches!(self.0, Repr::Int(_) | Repr::Uint(_))
    }

    /// Returns `true` if the number is stored as a floating-point value.
    #[must_use]
    pub const fn is_float(self) -> bool {
        matches!(self.0, Repr::Float(_))
    }

    /// Returns `true` if the number is stored as a signed 64-bit integer
    /// (`Int`).
    #[must_use]
    pub const fn is_signed(self) -> bool {
        matches!(self.0, Repr::Int(_))
    }

    /// Returns `true` if the number is stored as an unsigned 64-bit integer
    /// (`Uint`).
    #[must_use]
    pub const fn is_unsigned(self) -> bool {
        matches!(self.0, Repr::Uint(_))
    }
}

impl JsonFloat {
    /// Wraps a finite `f64` number.
    ///
    /// # Errors
    ///
    /// Returns [`JsonError::NonFiniteNumber`] for `NaN` and infinities.
    pub const fn new(value: f64) -> Result<Self, JsonError> {
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err(JsonError::NonFiniteNumber)
        }
    }

    /// Returns the wrapped `f64` value.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }

    const fn canonical_bits(self) -> u64 {
        (self.0 + 0.0).to_bits()
    }

    const fn canonical(self) -> f64 {
        f64::from_bits(self.canonical_bits())
    }
}

impl JsonString {
    /// Creates a JSON string from a UTF-8 `&str`.
    #[must_use]
    pub fn new(value: &str) -> Self {
        Self(Sds::from_str(value))
    }

    /// Creates a JSON string from a UTF-8 byte slice.
    ///
    /// # Errors
    ///
    /// Returns [`JsonError::InvalidUtf8`] if `value` is not valid UTF-8.
    pub fn from_bytes(value: &[u8]) -> Result<Self, JsonError> {
        let value = std::str::from_utf8(value).map_err(|_| JsonError::InvalidUtf8)?;

        Ok(Self::new(value))
    }

    /// Returns the string contents as `&str`.
    ///
    /// # Panics
    ///
    /// Panics if the underlying `Sds` is not valid UTF-8, which violates the
    /// `JsonString` invariant.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0
            .as_str()
            .expect("JsonString invariant: value is valid UTF-8")
    }

    /// Returns the string contents as raw bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_slice()
    }

    /// Returns the length of the string in bytes.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` if the string is empty.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl JsonArray {
    /// Creates an empty array.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Creates an empty array with at least the specified capacity.
    #[must_use]
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            entries: Vec::with_capacity(cap),
        }
    }

    /// Returns the number of elements.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if there are no elements.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of elements the array can hold without reallocating.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.entries.capacity()
    }

    /// Returns a reference to the element at `index`, or `None` if out of
    /// bounds.
    #[must_use]
    pub fn get(
        &self,
        index: usize,
    ) -> Option<&JsonValue> {
        self.entries.get(index)
    }

    /// Returns a mutable reference to the element at `index`, or `None` if out
    /// of bounds.
    pub fn get_mut(
        &mut self,
        index: usize,
    ) -> Option<&mut JsonValue> {
        self.entries.get_mut(index)
    }

    /// Appends a value to the end of the array.
    pub fn push(
        &mut self,
        value: JsonValue,
    ) {
        self.entries.push(value);
    }

    /// Removes and returns the last element, or `None` if the array is empty.
    #[must_use]
    pub fn pop(&mut self) -> Option<JsonValue> {
        self.entries.pop()
    }

    /// Inserts an element at `index`, shifting subsequent elements to the
    /// right.
    ///
    /// `index == len` appends to the end. Insertion is O(n) in the number of
    /// elements.
    ///
    /// # Errors
    ///
    /// Returns [`JsonError::IndexOutOfBounds`] if `index > len`.
    pub fn insert(
        &mut self,
        index: usize,
        element: JsonValue,
    ) -> Result<(), JsonError> {
        if index > self.entries.len() {
            return Err(JsonError::IndexOutOfBounds);
        }

        self.entries.insert(index, element);

        Ok(())
    }

    /// Replaces the element at `index` and returns the previous value.
    ///
    /// # Errors
    ///
    /// Returns [`JsonError::IndexOutOfBounds`] if `index >= len`.
    pub fn set(
        &mut self,
        index: usize,
        element: JsonValue,
    ) -> Result<JsonValue, JsonError> {
        let slot = self
            .entries
            .get_mut(index)
            .ok_or(JsonError::IndexOutOfBounds)?;

        Ok(std::mem::replace(slot, element))
    }

    /// Removes and returns the element at `index`, or `None` if out of bounds.
    ///
    /// Subsequent elements are shifted left, so removal is O(n).
    pub fn remove(
        &mut self,
        index: usize,
    ) -> Option<JsonValue> {
        if index >= self.entries.len() {
            return None;
        }

        Some(self.entries.remove(index))
    }

    /// Removes all elements, keeping the allocated capacity.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns an iterator over the elements in order.
    pub fn iter(&self) -> std::slice::Iter<'_, JsonValue> {
        self.entries.iter()
    }

    /// Returns a mutable iterator over the elements in order.
    pub fn iter_mut(&mut self) -> std::slice::IterMut<'_, JsonValue> {
        self.entries.iter_mut()
    }

    /// Consumes the array and returns its underlying `Vec<JsonValue>`.
    #[must_use]
    pub fn into_vec(self) -> Vec<JsonValue> {
        self.entries
    }
}

impl JsonObject {
    /// Creates an empty object.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Creates an empty object with at least the specified capacity.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            entries: Vec::with_capacity(capacity),
        }
    }

    /// Returns the number of members.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if there are no members.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of members the object can hold without reallocating.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.entries.capacity()
    }

    /// Returns the value associated with `key`, or `None` if the key is absent.
    ///
    /// Lookup is O(n) in the number of members.
    #[must_use]
    pub fn get(
        &self,
        key: &str,
    ) -> Option<&JsonValue> {
        let index = self.position(key)?;

        Some(&self.entries[index].1)
    }

    /// Returns a mutable reference to the value associated with `key`, or
    /// `None` if the key is absent.
    pub fn get_mut(
        &mut self,
        key: &str,
    ) -> Option<&mut JsonValue> {
        let index = self.position(key)?;

        Some(&mut self.entries[index].1)
    }

    /// Returns `true` if the object contains `key`.
    #[must_use]
    pub fn contains_key(
        &self,
        key: &str,
    ) -> bool {
        self.get(key).is_some()
    }

    /// Inserts or replaces the value for `key`, returning the previous value if
    /// any.
    ///
    /// If `key` already exists, its value is replaced while its original
    /// position in insertion order is preserved. Otherwise the pair is
    /// appended.
    pub fn insert(
        &mut self,
        key: &str,
        value: JsonValue,
    ) -> Option<JsonValue> {
        if let Some(index) = self.position(key) {
            return Some(std::mem::replace(&mut self.entries[index].1, value));
        }

        self.entries.push((JsonString::new(key), value));

        None
    }

    /// Removes the member with `key` and returns its value, or `None` if the
    /// key is absent.
    ///
    /// Remaining members keep their relative order.
    pub fn remove(
        &mut self,
        key: &str,
    ) -> Option<JsonValue> {
        let index = self.position(key)?;

        Some(self.entries.remove(index).1)
    }

    /// Removes all members, keeping the allocated capacity.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Iterates over `(key, value)` pairs in insertion order.
    #[must_use = "iterators are lazy and do nothing unless consumed"]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&str, &JsonValue)> + ExactSizeIterator {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value))
    }

    /// Iterates over `(key, &mut value)` pairs in insertion order.
    pub fn iter_mut(
        &mut self
    ) -> impl DoubleEndedIterator<Item = (&str, &mut JsonValue)> + ExactSizeIterator {
        self.entries
            .iter_mut()
            .map(|(key, value)| (key.as_str(), value))
    }

    /// Iterates over keys in insertion order.
    #[must_use = "iterators are lazy and do nothing unless consumed"]
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &str> + ExactSizeIterator {
        self.entries.iter().map(|(key, _)| key.as_str())
    }

    /// Iterates over values in insertion order.
    #[must_use = "iterators are lazy and do nothing unless consumed"]
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &JsonValue> + ExactSizeIterator {
        self.entries.iter().map(|(_, value)| value)
    }

    /// Builds an object from `(key, value)` pairs in O(n) average time.
    ///
    /// Duplicate keys keep the position of the first occurrence and the value
    /// of the last one. Preallocation is capped at `MAX_PREALLOC` entries.
    pub fn from_pairs<K, I>(pairs: I) -> Self
    where
        K: AsRef<str>,
        I: IntoIterator<Item = (K, JsonValue)>,
    {
        let pairs = pairs.into_iter();
        let initial_capacity = pairs.size_hint().0.min(MAX_PREALLOC);
        let mut object = Self::with_capacity(initial_capacity);
        let mut positions: HashMap<String, usize> = HashMap::with_capacity(initial_capacity);

        for (key, value) in pairs {
            let key = key.as_ref();

            if let Some(&index) = positions.get(key) {
                object.entries[index].1 = value;
                continue;
            }

            let index = object.entries.len();

            positions.insert(key.to_owned(), index);
            object.entries.push((JsonString::new(key), value));
        }

        object
    }

    fn position(
        &self,
        key: &str,
    ) -> Option<usize> {
        self.entries
            .iter()
            .position(|(entry_key, _)| entry_key.as_bytes() == key.as_bytes())
    }
}

impl Json {
    /// Creates a JSON document with the given root value.
    #[must_use]
    pub const fn new(root: JsonValue) -> Self {
        Self { root }
    }

    /// Returns a reference to the root value.
    #[must_use]
    pub const fn root(&self) -> &JsonValue {
        &self.root
    }

    /// Returns a mutable reference to the root value.
    pub const fn root_mut(&mut self) -> &mut JsonValue {
        &mut self.root
    }

    /// Consumes the document and returns its root value.
    #[must_use]
    pub fn into_root(self) -> JsonValue {
        self.root
    }

    /// Returns the maximum nesting depth of the root value.
    ///
    /// See [`JsonValue::depth`] for the depth definition.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.root.depth()
    }
}

impl JsonSeed {
    /// Returns the depth of a container opened at this point, if within limits.
    fn open<E: de::Error>(self) -> Result<usize, E> {
        let depth = self.depth + 1;

        JsonLimits::DEFAULT.check_depth(depth).map_err(E::custom)?;

        Ok(depth)
    }
}

impl Serialize for JsonValue {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Bool(b) => serializer.serialize_bool(*b),
            Self::Number(n) => n.serialize(serializer),
            Self::String(s) => s.serialize(serializer),
            Self::Array(array) => array.serialize(serializer),
            Self::Object(obj) => obj.serialize(serializer),
        }
    }
}

impl Serialize for Json {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        self.root.serialize(serializer)
    }
}

impl Serialize for JsonNumber {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        match self.0 {
            Repr::Int(n) => serializer.serialize_i64(n),
            Repr::Uint(n) => serializer.serialize_u64(n),
            Repr::Float(f) => serializer.serialize_f64(f.get()),
        }
    }
}

impl Serialize for JsonString {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl Serialize for JsonArray {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut seq = serializer.serialize_seq(Some(self.len()))?;

        for value in self {
            seq.serialize_element(value)?;
        }

        seq.end()
    }
}

impl Serialize for JsonObject {
    fn serialize<S>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut map = serializer.serialize_map(Some(self.len()))?;

        for (key, value) in self.iter() {
            map.serialize_entry(key, value)?;
        }

        map.end()
    }
}

impl<'de> Deserialize<'de> for JsonValue {
    /// Deserializes a JSON value and applies [`JsonLimits::DEFAULT`] depth
    /// limit.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        JsonSeed { depth: 0 }.deserialize(deserializer)
    }
}

impl<'de> Deserialize<'de> for Json {
    /// Deserializes a JSON document and applies [`JsonLimits::DEFAULT`] depth
    /// limit.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        let root = JsonValue::deserialize(deserializer)?;

        Ok(Self::new(root))
    }
}

impl<'de> DeserializeSeed<'de> for JsonSeed {
    type Value = JsonValue;

    fn deserialize<D>(
        self,
        deserializer: D,
    ) -> Result<JsonValue, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for JsonSeed {
    type Value = JsonValue;

    fn expecting(
        &self,
        formatter: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        formatter.write_str("a valid JSON value")
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::Null)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::Null)
    }

    fn visit_some<D>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        JsonSeed { depth: self.depth }.deserialize(deserializer)
    }

    fn visit_bool<E>(
        self,
        value: bool,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::Bool(value))
    }

    fn visit_i64<E>(
        self,
        value: i64,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::Number(JsonNumber::from_i64(value)))
    }

    fn visit_i128<E>(
        self,
        value: i128,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        let value =
            i64::try_from(value).map_err(|_| E::custom("integer is outside the i64 range"))?;

        Ok(JsonValue::Number(JsonNumber::from_i64(value)))
    }

    fn visit_u64<E>(
        self,
        value: u64,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::Number(JsonNumber::from_u64(value)))
    }

    fn visit_u128<E>(
        self,
        value: u128,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        let value =
            u64::try_from(value).map_err(|_| E::custom("integer is outside the u64 range"))?;

        Ok(JsonValue::Number(JsonNumber::from_u64(value)))
    }

    fn visit_f32<E>(
        self,
        value: f32,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        self.visit_f64(f64::from(value))
    }

    fn visit_f64<E>(
        self,
        value: f64,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        let number = JsonFloat::new(value).map_err(E::custom)?;

        Ok(JsonValue::Number(JsonNumber::from_float(number)))
    }

    fn visit_str<E>(
        self,
        value: &str,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::String(JsonString::new(value)))
    }

    fn visit_borrowed_str<E>(
        self,
        value: &'de str,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        self.visit_str(value)
    }

    fn visit_string<E>(
        self,
        value: String,
    ) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        Ok(JsonValue::String(JsonString::new(&value)))
    }

    fn visit_seq<A>(
        self,
        mut seq: A,
    ) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let depth = self.open()?;
        let capacity = seq.size_hint().unwrap_or(0).min(MAX_PREALLOC);
        let mut array = JsonArray::with_capacity(capacity);

        while let Some(value) = seq.next_element_seed(JsonSeed { depth })? {
            array.push(value);
        }

        Ok(JsonValue::Array(array))
    }

    fn visit_map<A>(
        self,
        mut map: A,
    ) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let depth = self.open()?;
        let capacity = map.size_hint().unwrap_or(0).min(MAX_PREALLOC);
        let mut pairs = Vec::with_capacity(capacity);

        while let Some(key) = map.next_key::<String>()? {
            let value = map.next_value_seed(JsonSeed { depth })?;
            pairs.push((key, value));
        }

        Ok(JsonValue::Object(JsonObject::from_pairs(pairs)))
    }
}

impl From<bool> for JsonValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for JsonValue {
    fn from(value: i64) -> Self {
        Self::Number(JsonNumber::from_i64(value))
    }
}

impl From<i64> for JsonNumber {
    fn from(value: i64) -> Self {
        Self::from_i64(value)
    }
}

impl From<u64> for JsonValue {
    fn from(value: u64) -> Self {
        Self::Number(JsonNumber::from_u64(value))
    }
}

impl From<u64> for JsonNumber {
    fn from(value: u64) -> Self {
        Self::from_u64(value)
    }
}

impl From<JsonNumber> for JsonValue {
    fn from(value: JsonNumber) -> Self {
        Self::Number(value)
    }
}

impl From<JsonString> for JsonValue {
    fn from(value: JsonString) -> Self {
        Self::String(value)
    }
}

impl From<&str> for JsonValue {
    fn from(value: &str) -> Self {
        Self::String(JsonString::new(value))
    }
}

impl From<JsonArray> for JsonValue {
    fn from(value: JsonArray) -> Self {
        Self::Array(value)
    }
}

impl From<JsonObject> for JsonValue {
    fn from(value: JsonObject) -> Self {
        Self::Object(value)
    }
}

impl From<&str> for JsonString {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for JsonString {
    fn from(value: String) -> Self {
        Self::new(&value)
    }
}

impl From<JsonFloat> for f64 {
    fn from(value: JsonFloat) -> Self {
        value.get()
    }
}

impl TryFrom<f64> for JsonFloat {
    type Error = JsonError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl TryFrom<f64> for JsonNumber {
    type Error = JsonError;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        Ok(Self::from_float(JsonFloat::new(value)?))
    }
}

impl IntoIterator for JsonArray {
    type Item = JsonValue;
    type IntoIter = std::vec::IntoIter<JsonValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

impl PartialEq for JsonObject {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        if self.entries.len() != other.entries.len() {
            return false;
        }

        let mut left: Vec<_> = self.entries.iter().collect();
        let mut right: Vec<_> = other.entries.iter().collect();

        left.sort_unstable_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

        right.sort_unstable_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));

        left.iter()
            .zip(right.iter())
            .all(|(a, b)| a.0 == b.0 && a.1 == b.1)
    }
}

impl PartialEq for JsonFloat {
    fn eq(
        &self,
        other: &Self,
    ) -> bool {
        self.0 == other.0
    }
}

impl PartialOrd for JsonFloat {
    fn partial_cmp(
        &self,
        other: &Self,
    ) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for JsonFloat {
    fn cmp(
        &self,
        other: &Self,
    ) -> std::cmp::Ordering {
        self.canonical().total_cmp(&other.canonical())
    }
}

impl Hash for JsonFloat {
    fn hash<H: std::hash::Hasher>(
        &self,
        state: &mut H,
    ) {
        self.canonical_bits().hash(state);
    }
}

impl Eq for JsonObject {}

impl Eq for JsonFloat {}

impl<'a> IntoIterator for &'a mut JsonArray {
    type Item = &'a mut JsonValue;
    type IntoIter = std::slice::IterMut<'a, JsonValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<'a> IntoIterator for &'a JsonArray {
    type Item = &'a JsonValue;
    type IntoIter = std::slice::Iter<'a, JsonValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl fmt::Display for JsonNumber {
    fn fmt(
        &self,
        f: &mut fmt::Formatter<'_>,
    ) -> fmt::Result {
        match self.0 {
            Repr::Int(n) => write!(f, "{n}"),
            Repr::Uint(n) => write!(f, "{n}"),
            Repr::Float(n) => {
                let value = n.get();
                let repr = value.to_string();

                // Сохраняем отличие Float(1.0) от Int(1).
                // Также корректно обрабатывается -0.0
                if !repr.contains('.') && !repr.contains('e') && !repr.contains('E') {
                    write!(f, "{repr}.0")
                } else {
                    f.write_str(&repr)
                }
            }
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use serde::de::DeserializeSeed;

    use super::*;

    #[test]
    fn serde_json_roundtrip_preserves_types_and_object_order() {
        let value = JsonValue::Object(JsonObject::from_pairs(vec![
            ("null".to_string(), JsonValue::Null),
            ("bool".to_string(), JsonValue::Bool(true)),
            (
                "int".to_string(),
                JsonValue::Number(JsonNumber::from_i64(-7)),
            ),
            (
                "uint".to_string(),
                JsonValue::Number(JsonNumber::from_u64(u64::MAX)),
            ),
            (
                "float".to_string(),
                JsonValue::Number(JsonNumber::from_float(JsonFloat::new(1.5).unwrap())),
            ),
            (
                "string".to_string(),
                JsonValue::String(JsonString::new("ключ \" \u{0}")),
            ),
            (
                "array".to_string(),
                JsonValue::Array({
                    let mut array = JsonArray::new();
                    array.push(JsonValue::Number(JsonNumber::from_i64(1)));
                    array.push(JsonValue::Array(JsonArray::new()));
                    array
                }),
            ),
            ("object".to_string(), JsonValue::Object(JsonObject::new())),
        ]));

        let text = serde_json::to_string(&value).unwrap();
        let back: JsonValue = serde_json::from_str(&text).unwrap();
        // Positive integers that fit i64 are canonicalized as Int.
        assert_eq!(back, value);
        assert_eq!(
            back.as_object().unwrap().keys().collect::<Vec<_>>(),
            vec!["null", "bool", "int", "uint", "float", "string", "array", "object"]
        );
        assert_eq!(serde_json::to_string(&back).unwrap(), text);
    }

    #[test]
    fn deserialize_rejects_non_finite_float_and_invalid_utf8() {
        let err = serde_json::from_str::<JsonValue>("[1e309]").unwrap_err();
        let msg = err.to_string().to_lowercase();

        assert!(
            msg.contains("not finite") || msg.contains("inf") || msg.contains("number"),
            "{msg}"
        );

        let err = JsonString::from_bytes(b"bad\xff").unwrap_err();

        assert_eq!(err, JsonError::InvalidUtf8);
    }

    #[test]
    fn object_duplicate_keys_keep_first_position_and_last_value() {
        let object = JsonObject::from_pairs(vec![
            ("a".to_string(), JsonValue::Number(JsonNumber::from_i64(1))),
            ("b".to_string(), JsonValue::Number(JsonNumber::from_i64(2))),
            ("a".to_string(), JsonValue::Number(JsonNumber::from_i64(3))),
        ]);

        assert_eq!(
            object.iter().collect::<Vec<_>>(),
            vec![
                ("a", &JsonValue::Number(JsonNumber::from_i64(3))),
                ("b", &JsonValue::Number(JsonNumber::from_i64(2)))
            ]
        );

        let value: JsonValue = serde_json::from_str(r#"{"a":1,"b":2,"a":3}"#).unwrap();
        let obj = value.as_object().unwrap();

        assert_eq!(
            obj.get("a"),
            Some(&JsonValue::Number(JsonNumber::from_i64(3)))
        );
        assert_eq!(obj.keys().collect::<Vec<_>>(), vec!["a", "b"]);
    }

    #[test]
    fn deserialize_enforces_depth_limit() {
        let value: JsonValue = JsonSeed { depth: 0 }
            .deserialize(&mut serde_json::Deserializer::from_str("[null]"))
            .unwrap();
        assert_eq!(value.depth(), 1);

        let err = JsonSeed {
            depth: JsonLimits::DEFAULT.max_depth,
        }
        .deserialize(&mut serde_json::Deserializer::from_str("[null]"))
        .unwrap_err()
        .to_string();

        assert!(err.contains("depth limit"), "{err}");
    }

    #[test]
    fn deserialize_rejects_integer_outside_i64_u64_range() {
        struct U128Deserializer;

        impl<'de> serde::Deserializer<'de> for U128Deserializer {
            type Error = serde::de::value::Error;

            fn deserialize_any<V>(
                self,
                visitor: V,
            ) -> Result<V::Value, Self::Error>
            where
                V: serde::de::Visitor<'de>,
            {
                visitor.visit_u128(u128::from(u64::MAX) + 1)
            }

            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
                bytes byte_buf option unit unit_struct newtype_struct seq tuple
                tuple_struct map struct enum identifier ignored_any
            }
        }

        struct I128Deserializer;

        impl<'de> serde::Deserializer<'de> for I128Deserializer {
            type Error = serde::de::value::Error;

            fn deserialize_any<V>(
                self,
                visitor: V,
            ) -> Result<V::Value, Self::Error>
            where
                V: serde::de::Visitor<'de>,
            {
                visitor.visit_i128(i128::from(i64::MIN) - 1)
            }

            serde::forward_to_deserialize_any! {
                bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
                bytes byte_buf option unit unit_struct newtype_struct seq tuple
                tuple_struct map struct enum identifier ignored_any
            }
        }

        let err = JsonSeed { depth: 0 }
            .deserialize(U128Deserializer)
            .unwrap_err()
            .to_string();

        assert!(err.contains("outside the u64 range"), "{err}");

        let err = JsonSeed { depth: 0 }
            .deserialize(I128Deserializer)
            .unwrap_err()
            .to_string();

        assert!(err.contains("outside the i64 range"), "{err}");
    }
}
