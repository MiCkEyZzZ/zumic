use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    convert::TryFrom,
};

use crate::{Dict, QuickList, Sds, SmartHash, Value};

/// Типы фреймов, поддерживаемые протоколом ZSP/RESP3.
#[derive(Debug, Clone, PartialEq)]
pub enum ZspFrame<'a> {
    /// ZSP: Simple String - +OK\r\n
    SimpleString(Cow<'a, str>),

    /// ZSP: Error - -ERR message\r\n
    FrameError(String),

    /// ZSP: Integer - :123\r\n
    Integer(i64),

    /// ZSP: Double - ,3.14\r\n
    Float(f64),

    /// ZSP: Boolean - #t\r\n или #f\r\n
    Bool(bool),

    /// ZSP: Binary String - $5\r\nhello\r\n
    /// None означает $-1\r\n
    BulkString(Option<Vec<u8>>),

    /// ZSP: Array - *2\r\n+item1\r\n+item2\r\n
    Array(Vec<ZspFrame<'a>>),

    /// ZSP: Map (Dictionary) - %2\r\n$3\r\nkey\r\n$5\r\nvalue\r\n
    Map(HashMap<Cow<'a, str>, ZspFrame<'a>>),

    /// ZSP: Set - ~3\r\n+member1\r\n+member2\r\n+member3\r\n
    Set(HashSet<ZspFrame<'a>>),

    /// ZSP: Push - >3\r\n+message\r\n+channel\r\n$7\r\npayload\r\n
    /// Используется для server-initiated messages (pub/sub)
    Push(Vec<ZspFrame<'a>>),

    /// ZSP РАСШИРЕНИЕ: [`ZSet`] -
    /// ^2\r\n$7\r\nmember1\r\n,1.5\r\n$7\r\nmember2\r\n,2.5\r\n Sorted Set
    /// с парами (member, score)
    ZSet(Vec<(String, f64)>),

    /// ZSP: Null - _\r\n
    Null,
}

impl TryFrom<Value> for ZspFrame<'_> {
    type Error = String;

    /// Пытается преобразовать `Value` в `ZspFrame`, обрабатывая
    /// различные типы.
    fn try_from(value: Value) -> Result<Self, Self::Error> {
        match value {
            Value::Str(s) => convert_sds_to_frame(s),
            Value::Int(i) => Ok(Self::Integer(i)),
            Value::Float(f) => Ok(Self::Float(f)),
            Value::Bool(b) => Ok(Self::Bool(b)),
            Value::List(list) => convert_quicklist(list),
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
    /// Преобразует `Sds` в бинарную строку в формате ZSP.
    fn from(value: Sds) -> Self {
        ZspFrame::BulkString(Some(value.to_vec()))
    }
}

// Для использования ZspFrame в HashSet
impl Eq for ZspFrame<'_> {}

impl std::hash::Hash for ZspFrame<'_> {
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

/// Преобразует `Sds` в фрейм ZSP. Пытается интерпретировать
/// как строку UTF-8.
///
/// # Errors
pub fn convert_sds_to_frame<'a>(sds: Sds) -> Result<ZspFrame<'a>, String> {
    let bytes = sds.as_ref();
    match std::str::from_utf8(bytes) {
        Ok(valid_str) => {
            // Проверяем на CR/LF для SimpleString
            if valid_str.contains('\r') || valid_str.contains('\n') {
                Ok(ZspFrame::BulkString(Some(bytes.to_vec())))
            } else {
                Ok(ZspFrame::SimpleString(Cow::Owned(valid_str.to_string())))
            }
        }
        Err(_) => Ok(ZspFrame::BulkString(Some(bytes.to_vec()))),
    }
}

/// Преобразует `QuickList<Sds>` в фрейм ZSP Array, оборачивая
/// каждый элемент в [`BinaryString`].
///
/// # Errors
pub fn convert_quicklist<'a>(list: QuickList<Sds>) -> Result<ZspFrame<'a>, String> {
    let mut frames = Vec::with_capacity(list.len());
    for item in list.iter() {
        frames.push(item.clone().into());
    }
    Ok(ZspFrame::Array(frames))
}

/// Преобразует `HashSet<Sds>` в RESP3 Set.
///
/// # Errors
pub fn convert_hashset_to_set<'a>(set: HashSet<Sds>) -> Result<ZspFrame<'a>, String> {
    let mut frames = HashSet::with_capacity(set.len());
    for item in set {
        frames.insert(convert_sds_to_frame(item)?);
    }
    Ok(ZspFrame::Set(frames))
}

/// Преобразует `HashSet<Sds>` в фрейм ZSP Array, пытаясь
/// представить каждый `Sds` как [`InlineString`] или [`BinaryString`].
///
/// # Errors
pub fn convert_hashset<'a>(set: HashSet<Sds>) -> Result<ZspFrame<'a>, String> {
    let mut frames = Vec::with_capacity(set.len());
    for item in set {
        frames.push(convert_sds_to_frame(item)?);
    }
    Ok(ZspFrame::Array(frames))
}

/// Преобразует `SmartHash` (аналог HashMap<Sds, Sds | Value>) в
/// фрейм словаря ZSP.
///
/// # Errors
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

/// Преобразует ZSet, представленный как `Dict<Sds, f64>`, во
/// фрейм ZSet (Vec<(String, f64)>).
///
/// # Errors
#[inline]
pub fn convert_zset<'a>(dict: Dict<Sds, f64>) -> Result<ZspFrame<'a>, String> {
    let mut pairs = Vec::with_capacity(dict.len());
    for (k_sds, &score) in dict.iter() {
        let key = String::from_utf8(k_sds.to_vec()).map_err(|e| format!("ZSet key error: {e}"))?;
        pairs.push((key, score));
    }
    Ok(ZspFrame::ZSet(pairs))
}

/// Помогает конвертировать Vec<Value> в ZspFrame::Array,
/// рекурсивно обрабатывая каждый элемент.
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
        let frame = convert_sds_to_frame(utf8).unwrap();

        assert_eq!(frame, ZspFrame::SimpleString("hello".into()));

        let bin = Sds::from_vec(vec![0xFF, 0xFE]);
        let frame = convert_sds_to_frame(bin.clone()).unwrap();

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

        let zsp = convert_quicklist(ql).unwrap();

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

        zs.insert(Sds::from_str("foo"), 1.1);
        zs.insert(Sds::from_str("bar"), 2.2);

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
        let zsp = convert_quicklist(ql).unwrap();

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
        zs.insert(Sds::from_vec(vec![0xFF]), 1.0);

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
