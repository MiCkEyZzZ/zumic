//! List commands for inserting, removing, retrieving, and inspecting list
//! elements.
//!
//! This module provides commands for manipulating list values stored in the
//! storage engine using [`QuickList`].
//!
//! The available commands include:
//!
//! - [`LPushCommand`] and [`RPushCommand`] insert elements at the head or tail.
//! - [`LPopCommand`] and [`RPopCommand`] remove and return elements from either
//!   end.
//! - [`LLenCommand`] returns the number of elements in a list.
//! - [`LRangeCommand`] retrieves elements within an inclusive index range,
//!   supporting negative indices relative to the end of the list.
//! - [`LSetCommand`] represents the `LSET` command, which is not implemented
//!   yet.
//! - [`LRemCommand`] represents the `LREM` command, which is not implemented
//!   yet.
//!
//! Push operations create a new list when the key does not exist and return
//! the updated list length. Pop operations return [`Value::Null`] when the
//! key is missing or the list is empty. Operations on existing values of
//! other types return [`StoreError::InvalidType`].

use crate::{CommandExecute, QuickList, Sds, StorageEngine, StoreError, Value};

/// Inserts an element at the beginning of a list.
#[derive(Debug)]
pub struct LPushCommand {
    /// Key identifying the list
    pub key: String,

    /// Element to insert
    pub value: String,
}

impl CommandExecute for LPushCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let element = Sds::from_str(&self.value);

        let mut list = match store.get(&key)? {
            Some(Value::List(list)) => list,
            Some(_) => return Err(StoreError::InvalidType),
            None => QuickList::new(64),
        };

        list.push_front(element);

        let len = i64::try_from(list.len()).map_err(|_| StoreError::InvalidType)?;

        store.set(&key, Value::List(list))?;

        Ok(Value::Int(len))
    }

    fn command_name(&self) -> &'static str {
        "LPUSH"
    }
}

/// Inserts an element at the end of a list.
#[derive(Debug)]
pub struct RPushCommand {
    /// Key identifying the list.
    pub key: String,

    /// Element to insert.
    pub value: String,
}

impl CommandExecute for RPushCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let element = Sds::from_str(&self.value);

        let mut list = match store.get(&key)? {
            Some(Value::List(list)) => list,
            Some(_) => return Err(StoreError::InvalidType),
            None => QuickList::new(64),
        };

        list.push_back(element);

        let len = i64::try_from(list.len()).map_err(|_| StoreError::InvalidType)?;

        store.set(&key, Value::List(list))?;

        Ok(Value::Int(len))
    }

    fn command_name(&self) -> &'static str {
        "RPUSH"
    }
}

/// Removes and returns the first element of a list.
#[derive(Debug)]
pub struct LPopCommand {
    /// Key identifying the list.
    pub key: String,
}

impl CommandExecute for LPopCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            Some(Value::List(mut list)) => {
                if let Some(elem) = list.pop_front() {
                    store.set(&key, Value::List(list))?;
                    Ok(Value::Str(elem))
                } else {
                    Ok(Value::Null)
                }
            }
            Some(_) => Err(StoreError::InvalidType),
            None => Ok(Value::Null),
        }
    }

    fn command_name(&self) -> &'static str {
        "LPOP"
    }
}

/// Removes and returns the last element of a list.
#[derive(Debug)]
pub struct RPopCommand {
    /// Key identifying the list.
    pub key: String,
}

impl CommandExecute for RPopCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            Some(Value::List(mut list)) => {
                if let Some(elem) = list.pop_back() {
                    store.set(&key, Value::List(list))?;
                    Ok(Value::Str(elem))
                } else {
                    Ok(Value::Null)
                }
            }
            Some(_) => Err(StoreError::InvalidType),
            None => Ok(Value::Null),
        }
    }

    fn command_name(&self) -> &'static str {
        "RPOP"
    }
}

/// Returns the number of elements in a list.
#[derive(Debug)]
pub struct LLenCommand {
    /// Key identifying the list.
    pub key: String,
}

impl CommandExecute for LLenCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            Some(Value::List(list)) => {
                let len = i64::try_from(list.len()).map_err(|_| StoreError::InvalidType)?;

                Ok(Value::Int(len))
            }
            Some(_) => Err(StoreError::InvalidType),
            None => Ok(Value::Int(0)),
        }
    }

    fn command_name(&self) -> &'static str {
        "LLEN"
    }
}

/// Returns a range of elements from a list.
#[derive(Debug)]
pub struct LRangeCommand {
    /// Key identifying the list.
    pub key: String,

    /// Zero-based starting index, or an offset from the end when negative.
    pub start: i64,

    /// Inclusive ending index, or an offset from the end when negative.
    pub stop: i64,
}

impl CommandExecute for LRangeCommand {
    #[allow(clippy::cast_possible_wrap)]
    #[allow(clippy::cast_sign_loss)]
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        match store.get(&key)? {
            Some(Value::List(mut list)) => {
                let len = list.len() as i64;
                let s = if self.start < 0 {
                    (len + self.start).max(0)
                } else {
                    self.start.min(len)
                } as usize;
                let e = if self.stop < 0 {
                    (len + self.stop).max(0)
                } else {
                    self.stop.min(len - 1)
                } as usize;
                let mut vec = Vec::new();
                for idx in s..=e.min(list.len().saturating_sub(1)) {
                    if let Some(elem) = list.get(idx) {
                        vec.push(elem.clone());
                    }
                }
                let ql = QuickList::from_iter(vec, 64);
                Ok(Value::List(ql))
            }
            Some(_) => Err(StoreError::InvalidType),
            None => Ok(Value::Null),
        }
    }

    fn command_name(&self) -> &'static str {
        "LRANGE"
    }
}

/// Replaces the element at a specified list index.
#[derive(Debug)]
pub struct LSetCommand {
    /// Key identifying the list.
    pub key: String,

    /// Zero-based index of the element to replace.
    pub index: i64,

    /// Replacement value.
    pub value: String,
}

impl CommandExecute for LSetCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("LSET is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "LSET"
    }
}

/// Removes matching elements from a list.
#[derive(Debug)]
pub struct LRemCommand {
    /// Key identifying the list.
    pub key: String,

    /// Number of matching elements to remove.
    ///
    /// A positive value removes elements from the head, a negative value
    /// removes elements from the tail, and zero removes all matching elements.
    pub count: i64,

    /// Value to match when removing elements.
    pub value: String,
}

impl CommandExecute for LRemCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("LREM is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "LREM"
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryStore;

    // Вспомогательная функция для создания нового хранилища в памяти.
    fn create_store() -> StorageEngine {
        StorageEngine::Memory(InMemoryStore::new())
    }

    #[test]
    fn test_lpush_and_llen_and_lpop() {
        let mut store = create_store();
        let cmd = LPushCommand {
            key: "l".into(),
            value: "one".into(),
        };

        assert_eq!(cmd.execute(&mut store).unwrap(), Value::Int(1));

        let cmd2 = LPushCommand {
            key: "l".into(),
            value: "two".into(),
        };

        assert_eq!(cmd2.execute(&mut store).unwrap(), Value::Int(2));

        let llen = LLenCommand { key: "l".into() };

        assert_eq!(llen.execute(&mut store).unwrap(), Value::Int(2));

        let lpop = LPopCommand { key: "l".into() };

        assert_eq!(
            lpop.execute(&mut store).unwrap(),
            Value::Str(Sds::from_str("two"))
        );
        assert_eq!(
            LLenCommand { key: "l".into() }.execute(&mut store).unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn test_rpush_and_rpop() {
        let mut store = create_store();
        let cmd = RPushCommand {
            key: "r".into(),
            value: "a".into(),
        };

        assert_eq!(cmd.execute(&mut store).unwrap(), Value::Int(1));

        let cmd2 = RPushCommand {
            key: "r".into(),
            value: "b".into(),
        };

        assert_eq!(cmd2.execute(&mut store).unwrap(), Value::Int(2));

        let rpop = RPopCommand { key: "r".into() };

        assert_eq!(
            rpop.execute(&mut store).unwrap(),
            Value::Str(Sds::from_str("b"))
        );
        assert_eq!(
            LLenCommand { key: "r".into() }.execute(&mut store).unwrap(),
            Value::Int(1)
        );
    }

    #[test]
    fn test_lrange_positive_and_negative() {
        let mut store = create_store();

        for v in &["x", "y", "z"] {
            RPushCommand {
                key: "lr".into(),
                value: v.to_string(),
            }
            .execute(&mut store)
            .unwrap();
        }

        // Извлечение полного диапазона с start=0 и stop=-1.
        let range = LRangeCommand {
            key: "lr".into(),
            start: 0,
            stop: -1,
        };
        let list = match range.execute(&mut store).unwrap() {
            Value::List(l) => l.into_iter().collect::<Vec<_>>(),
            _ => panic!(),
        };

        assert_eq!(
            list,
            vec![Sds::from_str("x"), Sds::from_str("y"), Sds::from_str("z"),]
        );

        // Извлечение только элемента с индексом 1.
        let range2 = LRangeCommand {
            key: "lr".into(),
            start: 1,
            stop: 1,
        };
        let list2 = match range2.execute(&mut store).unwrap() {
            Value::List(l) => l.into_iter().collect::<Vec<_>>(),
            _ => panic!(),
        };

        assert_eq!(list2, vec![Sds::from_str("y")]);
    }

    #[test]
    fn test_len_and_pop_nonexistent_and_type_error() {
        let mut store = create_store();

        // Для несуществующего ключа, LLen должен вернуть 0, а LPop вернуть
        // Null.
        assert_eq!(
            LLenCommand { key: "no".into() }
                .execute(&mut store)
                .unwrap(),
            Value::Int(0)
        );
        assert_eq!(
            LPopCommand { key: "no".into() }
                .execute(&mut store)
                .unwrap(),
            Value::Null
        );

        // Если ключ существует, но это не список, то LPush должен вернуть
        // ошибку InvalidType.
        store.set(&Sds::from_str("k"), Value::Int(5)).unwrap();

        assert!(matches!(
            LPushCommand {
                key: "k".into(),
                value: "v".into(),
            }
            .execute(&mut store),
            Err(StoreError::InvalidType)
        ));
    }
}
