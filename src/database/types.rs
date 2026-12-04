//! Dynamically typed value type used by the storage engine.
//!
//! Defines [`Value`], the tagged union covering strings, numbers, collections,
//! bitmaps, and streams, together with ZDB binary serialization and typed
//! accessor helpers.

use std::{collections::HashSet, io::Cursor};

use ordered_float::OrderedFloat;
use serde::{Deserialize, Serialize};

use super::{Bitmap, Dict, Hll, QuickList, Sds, SkipList, SmartHash, StreamEntry};
use crate::{
    engine::{decode, encode},
    StoreError, StoreResult,
};

/// A dynamically typed value supported by the storage engine.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum Value {
    /// A binary-safe string
    Str(Sds),

    /// A signed 64-bit integer
    Int(i64),

    /// A 64-bit floating-point number
    Float(f64),

    /// A boolean value
    Bool(bool),

    /// Represents the absence of a value or a null result
    Null,

    /// A list of binary-safe strings backed by a quick list
    List(QuickList<Sds>),

    /// A heterogeneous array of values
    Array(Vec<Value>),

    /// A hash table backed by the `SmartHash` data structure
    Hash(SmartHash),

    /// A sorted set that associates each member with a floating-point score
    ZSet {
        /// Maps each member to its score
        dict: Dict<Sds, f64>,

        /// Maintains members ordered by score
        sorted: SkipList<OrderedFloat<f64>, Sds>,
    },

    /// A set of unique binary-safe string members
    Set(HashSet<Sds>),

    /// A [`HyperLogLog`] structure for approximate cardinality estimation
    HyperLogLog(Box<Hll>),

    /// A stream containing entries identified by IDs and field-value data
    SStream(Vec<StreamEntry>),

    /// A bit array used by bit-oriented commands such as `SETBIT`, `GETBIT`,
    /// `BITCOUNT`, and `BITOP`
    Bitmap(Bitmap),
}

impl Value {
    /// Serializes this value using the ZDB binary encoding.
    ///
    /// # Panics
    ///
    /// Panics if serialization fails. This method treats serialization
    /// failures as unrecoverable because values are expected to satisfy the
    /// encoder's invariants.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = Vec::new();
        encode::write_value(&mut buf, self).expect("ZDB serialization failed");
        buf
    }

    /// Deserializes a value from the ZDB binary encoding.
    ///
    /// # Errors
    ///
    /// - `StoreError::SerdeError` if the input cannot be decoded. The
    ///   underlying decoding error is converted to its string representation.
    pub fn from_bytes(bytes: &[u8]) -> StoreResult<Value> {
        let mut cursor = Cursor::new(bytes);
        decode::read_value(&mut cursor).map_err(|e| StoreError::SerdeError(e.to_string()))
    }

    /// Returns the array contents if this value is an array.
    #[must_use]
    pub const fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(v) => Some(v),
            _ => None,
        }
    }

    /// Returns a mutable reference to the array contents if this value is an
    /// array.
    #[must_use]
    pub const fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Value::Array(v) => Some(v),
            _ => None,
        }
    }

    /// Returns the string contents if this value is a string.
    #[must_use]
    pub const fn as_str(&self) -> Option<&Sds> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Returns the integer value if this value is an integer.
    #[must_use]
    pub const fn as_int(&self) -> Option<i64> {
        match self {
            Value::Int(i) => Some(*i),
            _ => None,
        }
    }
}
