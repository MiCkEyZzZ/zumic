//! ZSP frame value types.

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    convert::TryFrom,
};

use crate::{Dict, QuickList, Sds, SmartHash, StandardDictType, Value};

/// Represents a frame supported by the ZSP/RESP3 protocol.
#[derive(Debug, Clone, PartialEq)]
pub enum ZspFrame<'a> {
    /// A simple UTF-8 string, encoded as `+OK\r\n`.
    SimpleString(Cow<'a, str>),

    /// An error message, encoded as `-ERR message\r\n`.
    FrameError(String),

    /// A signed integer, encoded as `:123\r\n`.
    Integer(i64),

    /// A floating-point number, encoded as `,3.14\r\n`.
    Float(f64),

    /// A boolean, encoded as `#t\r\n` or `#f\r\n`.
    Bool(bool),

    /// A binary string, encoded as `$5\r\nhello\r\n`.
    ///
    /// `None` represents a null bulk string, encoded as `$-1\r\n`.
    BulkString(Option<Vec<u8>>),

    /// An ordered sequence of frames, encoded using the array prefix.
    ///
    /// For example, `*2\r\n+item1\r\n+item2\r\n`.
    Array(Vec<ZspFrame<'a>>),

    /// A dictionary mapping UTF-8 string keys to frames.
    ///
    /// The map is encoded using the ZSP/RESP3 map prefix.
    Map(HashMap<Cow<'a, str>, ZspFrame<'a>>),

    /// A collection of unique frames, encoded using the set prefix.
    Set(HashSet<ZspFrame<'a>>),

    /// A server-initiated sequence of frames, encoded using the push prefix.
    ///
    /// This variant is intended for messages such as pub/sub notifications.
    Push(Vec<ZspFrame<'a>>),

    /// A ZSP sorted-set extension containing `(member, score)` pairs.
    ///
    /// Members are stored as UTF-8 strings and scores as `f64` values.
    ZSet(Vec<(String, f64)>),

    /// The protocol null value, encoded as `_\r\n`.
    Null,
}

impl TryFrom<Value> for ZspFrame<'_> {
    type Error = String;

    /// Converts a storage [`Value`] into its corresponding protocol frame.
    fn try_from(value: Value) -> Result<Self, Self::Error> {
        match value {
            Value::Str(s) => Ok(convert_sds_to_frame(s)),
            Value::Int(i) => Ok(Self::Integer(i)),
            Value::Float(f) => Ok(Self::Float(f)),
            Value::Bool(b) => Ok(Self::Bool(b)),
            Value::List(list) => Ok(convert_quicklist(&list)),
            Value::Set(set) => convert_hashset_to_set(set),
            Value::Hash(smart_hash) => convert_smart_hash(smart_hash),
            Value::ZSet { dict, .. } => convert_zset(dict),
            Value::Null => Ok(ZspFrame::Null),
            Value::Array(arr) => convert_array(arr),
            Value::Bitmap(bmp) => Ok(ZspFrame::BulkString(Some(bmp.as_bytes().to_vec()))),
            Value::HyperLogLog(_) | Value::SStream(_) => Err("Unsupported data type".into()),
        }
    }
}

impl From<Sds> for ZspFrame<'_> {
    /// Converts an [`Sds`] value into an owned binary-string frame.
    fn from(value: Sds) -> Self {
        ZspFrame::BulkString(Some(value.to_vec()))
    }
}

// Enables `ZspFrame` values to be stored in a `HashSet`.
impl Eq for ZspFrame<'_> {}

impl std::hash::Hash for ZspFrame<'_> {
    /// Hashes a frame using its variant discriminant and variant-specific data.
    fn hash<H: std::hash::Hasher>(
        &self,
        state: &mut H,
    ) {
        match self {
            ZspFrame::SimpleString(s) => {
                0u8.hash(state);
                s.hash(state);
            }
            ZspFrame::FrameError(e) => {
                1u8.hash(state);
                e.hash(state);
            }
            ZspFrame::Integer(i) => {
                2u8.hash(state);
                i.hash(state);
            }
            ZspFrame::Float(f) => {
                3u8.hash(state);
                f.to_bits().hash(state);
            }
            ZspFrame::Bool(b) => {
                4u8.hash(state);
                b.hash(state);
            }
            ZspFrame::BulkString(opt) => {
                5u8.hash(state);
                opt.hash(state);
            }
            ZspFrame::Null => {
                6u8.hash(state);
            }
            ZspFrame::Array(arr) => {
                7u8.hash(state);
                arr.len().hash(state);
            }
            ZspFrame::Map(dict) => {
                8u8.hash(state);
                dict.len().hash(state);
            }
            ZspFrame::Set(set) => {
                9u8.hash(state);
                set.len().hash(state);
            }
            ZspFrame::Push(push) => {
                10u8.hash(state);
                push.len().hash(state);
            }
            ZspFrame::ZSet(zset) => {
                11u8.hash(state);
                zset.len().hash(state);
            }
        }
    }
}

#[allow(clippy::needless_pass_by_value)]
/// Converts an [`Sds`] value into the most suitable string frame.
#[must_use]
pub fn convert_sds_to_frame(sds: Sds) -> ZspFrame<'static> {
    let bytes = sds.as_ref();

    match std::str::from_utf8(bytes) {
        Ok(valid_str) if !valid_str.contains(['\r', '\n']) => {
            ZspFrame::SimpleString(Cow::Owned(valid_str.to_string()))
        }
        _ => ZspFrame::BulkString(Some(bytes.to_vec())),
    }
}

/// Converts a [`QuickList`] of [`Sds`] values into an array frame.
#[must_use]
pub fn convert_quicklist<'a>(list: &QuickList<Sds>) -> ZspFrame<'a> {
    let mut frames = Vec::with_capacity(list.len());

    for item in list.iter() {
        frames.push(item.clone().into());
    }

    ZspFrame::Array(frames)
}

#[allow(clippy::unnecessary_wraps)]
#[allow(clippy::implicit_hasher)]
/// Converts a set of [`Sds`] values into a ZSP/RESP3 set frame.
///
/// # Errors
///
/// - This function currently returns `Ok` for all inputs; the `Result` return
///   type is retained for API compatibility.
pub fn convert_hashset_to_set<'a>(set: HashSet<Sds>) -> Result<ZspFrame<'a>, String> {
    let mut frames = HashSet::with_capacity(set.len());
    for item in set {
        frames.insert(convert_sds_to_frame(item));
    }

    Ok(ZspFrame::Set(frames))
}

#[allow(clippy::unnecessary_wraps)]
#[allow(clippy::implicit_hasher)]
/// Converts a set of [`Sds`] values into a ZSP array frame.
///
/// # Errors
///
/// - This function currently returns `Ok` for all inputs; the `Result` return
///   type is retained for API compatibility.
pub fn convert_hashset<'a>(set: HashSet<Sds>) -> Result<ZspFrame<'a>, String> {
    let mut frames = Vec::with_capacity(set.len());

    for item in set {
        frames.push(convert_sds_to_frame(item));
    }

    Ok(ZspFrame::Array(frames))
}

/// Converts a [`SmartHash`] into a ZSP map frame.
///
/// # Errors
///
/// - Returns an error if any key contains invalid UTF-8. The error includes
///   details from the UTF-8 decoding failure.
#[inline]
pub fn convert_smart_hash<'a>(mut smart: SmartHash) -> Result<ZspFrame<'a>, String> {
    let mut map = HashMap::with_capacity(smart.len());
    for (k, v) in smart.iter() {
        let key = String::from_utf8(k.to_vec()).map_err(|e| format!("Invalid hash key: {e}"))?;
        let key_cow: Cow<'a, str> = Cow::Owned(key);
        let frame = v.clone().into();
        map.insert(key_cow, frame);
    }
    Ok(ZspFrame::Map(map))
}

#[allow(clippy::unnecessary_wraps)]
#[allow(clippy::needless_pass_by_value)]
#[allow(clippy::explicit_iter_loop)]
/// Converts a sorted-set dictionary into a ZSP `ZSet` frame.
///
/// # Errors
///
/// - Returns an error if a member key contains invalid UTF-8. The error
///   includes details from the UTF-8 decoding failure.
#[inline]
pub fn convert_zset<'a>(dict: Dict<Sds, f64, StandardDictType>) -> Result<ZspFrame<'a>, String> {
    let mut pairs = Vec::with_capacity(dict.len());
    for (k_sds, &score) in dict.iter() {
        let key = String::from_utf8(k_sds.to_vec()).map_err(|e| format!("ZSet key error: {e}"))?;

        pairs.push((key, score));
    }

    Ok(ZspFrame::ZSet(pairs))
}

/// Recursively converts a vector of storage values into an array frame.
#[inline]
fn convert_array<'a>(arr: Vec<Value>) -> Result<ZspFrame<'a>, String> {
    let mut frames = Vec::with_capacity(arr.len());
    for v in arr {
        frames.push(
            ZspFrame::try_from(v).map_err(|e| format!("Converting Array element failed: {e}"))?,
        );
    }
    Ok(ZspFrame::Array(frames))
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use super::*;

    #[test]
    fn test_convert_smart_hash() {
        let mut sh = SmartHash::new();

        sh.insert(Sds::from_str("key1"), Sds::from_str("val1"));
        sh.insert(Sds::from_str("key2"), Sds::from_str("val2"));

        let frame = convert_smart_hash(sh).unwrap();

        if let ZspFrame::Map(dict) = frame {
            assert_eq!(
                dict.get("key1"),
                Some(&ZspFrame::BulkString(Some(b"val1".to_vec())))
            );
            assert_eq!(
                dict.get("key2"),
                Some(&ZspFrame::BulkString(Some(b"val2".to_vec())))
            );
        } else {
            panic!("Expected Map frame");
        }
    }

    #[test]
    fn test_handle_sds_utf8_and_binary() {
        let utf8 = Sds::from_str("hello");
        let frame = convert_sds_to_frame(utf8);

        assert_eq!(frame, ZspFrame::SimpleString("hello".into()));

        let bin = Sds::from_vec(vec![0xFF, 0xFE]);
        let frame = convert_sds_to_frame(bin.clone());

        assert_eq!(frame, ZspFrame::BulkString(Some(bin.to_vec())));
    }

    #[test]
    fn test_hashset_to_resp3_set() {
        let mut hs = HashSet::new();

        hs.insert(Sds::from_str("x"));
        hs.insert(Sds::from_str("y"));

        let zsp = convert_hashset_to_set(hs).unwrap();

        if let ZspFrame::Set(set) = zsp {
            assert_eq!(set.len(), 2);
        } else {
            panic!("Expected Set frame");
        }
    }

    #[test]
    fn test_convert_quicklist_to_array() {
        let mut ql = QuickList::new(16);

        ql.push_back(Sds::from_str("a"));
        ql.push_back(Sds::from_str("b"));

        let zsp = convert_quicklist(&ql);

        if let ZspFrame::Array(vec) = zsp {
            let strs: Vec<_> = vec
                .into_iter()
                .map(|f| {
                    if let ZspFrame::BulkString(Some(b)) = f {
                        String::from_utf8(b).unwrap()
                    } else {
                        panic!("Expected BulkString");
                    }
                })
                .collect();

            assert_eq!(strs, vec!["a", "b"]);
        } else {
            panic!("Expected Array frame");
        }
    }

    #[test]
    fn test_convert_hashset_order_independent() {
        let mut hs = HashSet::new();

        hs.insert(Sds::from_str("x"));
        hs.insert(Sds::from_str("y"));

        let zsp = convert_hashset(hs).unwrap();

        if let ZspFrame::Array(vec) = zsp {
            let mut got: Vec<_> = vec
                .into_iter()
                .map(|f| match f {
                    ZspFrame::SimpleString(Cow::Borrowed(s)) => s.to_string(),
                    ZspFrame::SimpleString(Cow::Owned(s)) => s,
                    ZspFrame::BulkString(Some(b)) => String::from_utf8(b).unwrap(),
                    _ => panic!(),
                })
                .collect();
            got.sort();

            assert_eq!(got, vec!["x".to_string(), "y".to_string()]);
        } else {
            panic!("Expected Array frame");
        }
    }

    #[test]
    fn test_try_from_value_various() {
        assert_eq!(
            ZspFrame::try_from(Value::Int(10)).unwrap(),
            ZspFrame::Integer(10)
        );
        assert_eq!(ZspFrame::try_from(Value::Null).unwrap(), ZspFrame::Null);
    }

    #[test]
    fn test_convert_zset_to_frame() {
        let mut zs = Dict::new();

        zs.insert(Sds::from_str("foo"), 1.1).unwrap();
        zs.insert(Sds::from_str("bar"), 2.2).unwrap();

        let result = convert_zset(zs).unwrap();

        if let ZspFrame::ZSet(mut pairs) = result {
            pairs.sort_by(|a, b| a.0.cmp(&b.0));

            assert_eq!(
                pairs,
                vec![("bar".to_string(), 2.2), ("foo".to_string(), 1.1)]
            );
        } else {
            panic!("Expected ZSet frame");
        }
    }

    #[test]
    fn test_try_from_value_str_valid_and_invalid_utf8() {
        let valid = Sds::from_str("abc");
        let invalid = Sds::from_vec(vec![0xFF, 0xFE]);

        assert_eq!(
            ZspFrame::try_from(Value::Str(valid.clone())).unwrap(),
            ZspFrame::SimpleString("abc".into())
        );

        let frame = ZspFrame::try_from(Value::Str(invalid.clone())).unwrap();

        assert_eq!(frame, ZspFrame::BulkString(Some(invalid.to_vec())));
    }

    #[test]
    fn test_empty_quicklist() {
        let ql = QuickList::new(16);
        let zsp = convert_quicklist(&ql);

        assert_eq!(zsp, ZspFrame::Array(vec![]));
    }

    #[test]
    fn test_convert_empty_hashset() {
        let hs = HashSet::new();
        let zsp = convert_hashset(hs).unwrap();

        assert_eq!(zsp, ZspFrame::Array(vec![]));
    }

    #[test]
    fn test_convert_empty_hashmap() {
        let hm: HashMap<Sds, Sds> = HashMap::new();
        let zsp = convert_smart_hash(SmartHash::from_iter(hm)).unwrap();

        assert_eq!(zsp, ZspFrame::Map(HashMap::new()));
        assert_eq!(zsp, ZspFrame::Map(HashMap::new()));
    }

    #[test]
    fn test_convert_hashmap_with_invalid_utf8_key() {
        let mut hm = HashMap::new();

        hm.insert(Sds::from_vec(vec![0xFF]), Sds::from_str("val"));

        let err = convert_smart_hash(SmartHash::from_iter(hm)).unwrap_err();

        assert!(err.contains("Invalid hash key"));
    }

    #[test]
    fn test_convert_zset_with_invalid_utf8_key() {
        let mut zs = Dict::new();
        zs.insert(Sds::from_vec(vec![0xFF]), 1.0).unwrap();

        let err = convert_zset(zs).unwrap_err();

        assert!(err.contains("ZSet key error"));
    }

    #[test]
    fn test_arcbytes_into_binarytring() {
        let arc = Sds::from_str("hello");
        let frame: ZspFrame<'_> = arc.clone().into();

        assert_eq!(frame, ZspFrame::BulkString(Some(arc.to_vec())));
    }
}
