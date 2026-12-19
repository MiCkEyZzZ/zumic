//! String commands for storing, retrieving, and modifying string values.
//!
//! This module provides commands for managing string values in the storage
//! engine, including single-key and multi-key operations, conditional
//! insertion, string concatenation, length queries, and substring retrieval.
//!
//! The available commands follow the Redis string command conventions:
//!
//! - [`SetCommand`] stores a value under a key, replacing any existing value.
//! - [`GetCommand`] retrieves the value associated with a key.
//! - [`SetNxCommand`] stores a value only if the key does not exist.
//! - [`MSetCommand`] stores multiple key-value pairs in one operation.
//! - [`MGetCommand`] retrieves string values for multiple keys.
//! - [`StrLenCommand`] returns the byte length of a string value.
//! - [`AppendCommand`] appends data to a string and returns its resulting byte
//!   length.
//! - [`GetRangeCommand`] retrieves a substring using start and end byte
//!   indices, supporting negative indices relative to the end of the string.
//!
//! Commands return their results as [`Value`] instances. Missing keys are
//! handled according to each command's semantics, while operations requiring
//! string values reject incompatible types with [`StoreError::InvalidType`].
//! Multi-key retrieval returns its results as a [`Value::List`] backed by
//! [`QuickList`].

use crate::{CommandExecute, QuickList, Sds, StorageEngine, StoreError, Value};

/// Sets the value associated with a key.
///
/// The existing value, if any, is replaced.
#[derive(Debug)]
pub struct SetCommand {
    /// Key whose value will be set
    pub key: String,

    /// Value to associate with the key
    pub value: Value,
}

impl CommandExecute for SetCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        store.set(&Sds::from_str(self.key.as_str()), self.value.clone())?;
        Ok(Value::Null)
    }

    fn command_name(&self) -> &'static str {
        "SET"
    }
}

/// Retrieves the value associated with a key.
#[derive(Debug)]
pub struct GetCommand {
    /// Key whose value will be retrieved.
    pub key: String,
}

impl CommandExecute for GetCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let result = store.get(&Sds::from_str(self.key.as_str()));

        match result {
            Ok(Some(value)) => Ok(value),
            Ok(None) => Ok(Value::Null),
            Err(e) => Err(e),
        }
    }

    fn command_name(&self) -> &'static str {
        "GET"
    }
}

/// Sets a key only if it does not already exist.
#[derive(Debug)]
pub struct SetNxCommand {
    /// Key to check and potentially update.
    pub key: String,

    /// Value to store if the key does not exist.
    pub value: Value,
}

impl CommandExecute for SetNxCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let exists = store.get(&key)?.is_some();

        if exists {
            Ok(Value::Int(0))
        } else {
            store.set(&key, self.value.clone())?;

            Ok(Value::Int(1))
        }
    }

    fn command_name(&self) -> &'static str {
        "SETNX"
    }
}

/// Sets multiple key-value pairs in a single storage operation.
#[derive(Debug)]
pub struct MSetCommand {
    /// Key-value pairs to store.
    pub entries: Vec<(String, Value)>,
}

impl CommandExecute for MSetCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let mut keys: Vec<Sds> = Vec::with_capacity(self.entries.len());

        for (k, _) in &self.entries {
            keys.push(Sds::from_str(k));
        }

        let converted: Vec<(&Sds, Value)> = keys
            .iter()
            .zip(self.entries.iter().map(|(_, v)| v.clone()))
            .collect();

        store.mset(converted)?;

        Ok(Value::Null)
    }

    fn command_name(&self) -> &'static str {
        "MSET"
    }
}

/// Retrieves values associated with multiple keys.
#[derive(Debug)]
pub struct MGetCommand {
    /// Keys whose values will be retrieved.
    pub keys: Vec<String>,
}

impl CommandExecute for MGetCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let converted_keys: Vec<Sds> = self.keys.iter().map(|k| Sds::from_str(k)).collect();
        let key_refs: Vec<&Sds> = converted_keys.iter().collect();
        let values = store.mget(&key_refs)?;
        let vec: Vec<Sds> = values
            .into_iter()
            .map(|opt| match opt {
                Some(Value::Str(s)) => Ok(s),
                Some(_) => Err(StoreError::WrongType("Неверный тип".into())),
                None => Ok(Sds::from_str("")), // пустая строка для None
            })
            .collect::<Result<_, _>>()?;
        let mut list = QuickList::new(64);

        for item in vec {
            list.push_back(item);
        }

        Ok(Value::List(list))
    }

    fn command_name(&self) -> &'static str {
        "MGET"
    }
}

/// Returns the length of the string value associated with a key.
#[derive(Debug)]
pub struct StrLenCommand {
    /// Key whose string length will be retrieved.
    pub key: String,
}

impl CommandExecute for StrLenCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        if let Some(value) = store.get(&key)? {
            if let Value::Str(ref s) = value {
                let len = i64::try_from(s.len()).map_err(|_| StoreError::InvalidType)?;

                Ok(Value::Int(len))
            } else {
                Err(StoreError::InvalidType)
            }
        } else {
            Ok(Value::Int(0))
        }
    }

    fn command_name(&self) -> &'static str {
        "STRLEN"
    }
}

/// Appends data to the string value associated with a key.
#[derive(Debug)]
pub struct AppendCommand {
    /// Key whose string value will be extended.
    pub key: String,

    /// Data to append to the existing string.
    pub value: String,
}

impl CommandExecute for AppendCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let append_data = self.value.as_bytes();

        match store.get(&key)? {
            Some(Value::Str(ref s)) => {
                let mut result = Vec::with_capacity(s.len() + append_data.len());

                result.extend_from_slice(s);
                result.extend_from_slice(append_data);

                let result = Sds::from_vec(result);

                store.set(&key, Value::Str(result.clone()))?;

                let len = i64::try_from(result.len()).map_err(|_| StoreError::InvalidType)?;

                Ok(Value::Int(len))
            }
            Some(_) => Err(StoreError::InvalidType),
            None => {
                let new_value = Sds::from_vec(append_data.to_vec());

                store.set(&key, Value::Str(new_value.clone()))?;

                let len = i64::try_from(new_value.len()).map_err(|_| StoreError::InvalidType)?;

                Ok(Value::Int(len))
            }
        }
    }

    fn command_name(&self) -> &'static str {
        "APPEND"
    }
}

/// Retrieves a substring using the specified start and end indices.
#[derive(Debug)]
pub struct GetRangeCommand {
    /// Key whose string value will be sliced.
    pub key: String,

    /// Starting byte index of the requested range.
    ///
    /// Negative values are interpreted relative to the end of the string.
    pub start: i64,

    /// Ending byte index of the requested range.
    ///
    /// Negative values are interpreted relative to the end of the string.
    pub end: i64,
}

impl CommandExecute for GetRangeCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        if let Some(value) = store.get(&key)? {
            if let Value::Str(ref s) = value {
                // Получаем результат из s.as_str() и обрабатываем возможную
                // ошибку
                let s = s.as_str().map_err(|_| StoreError::InvalidType)?; // Преобразуем ошибку в StoreError
                let len = i64::try_from(s.len()).map_err(|_| StoreError::InvalidType)?;
                // Приведение отрицательных индексов
                let start = if self.start < 0 {
                    len + self.start
                } else {
                    self.start
                };
                let end = if self.end < 0 {
                    len + self.end
                } else {
                    self.end
                };
                let len = i64::try_from(s.len()).map_err(|_| StoreError::InvalidType)?;
                let start =
                    usize::try_from(start.clamp(0, len)).map_err(|_| StoreError::InvalidType)?;
                let end = usize::try_from(end.clamp(i64::try_from(start).unwrap_or(len), len))
                    .map_err(|_| StoreError::InvalidType)?;
                let result = &s[start..end];

                return Ok(Value::Str(Sds::from_str(result)));
            }

            return Err(StoreError::InvalidType);
        }
        Ok(Value::Null)
    }

    fn command_name(&self) -> &'static str {
        "GETRANGE"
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
    fn test_set_and_get() {
        let mut store = create_store();

        let set_cmd = SetCommand {
            key: "test_key".to_string(),
            value: Value::Str(Sds::from_str("test_value")),
        };

        let result = set_cmd.execute(&mut store);
        assert!(result.is_ok(), "SetCommand failed: {result:?}");

        let get_cmd = GetCommand {
            key: "test_key".to_string(),
        };

        let result = get_cmd.execute(&mut store);
        assert!(result.is_ok(), "GetCommand failed: {result:?}");

        assert_eq!(result.unwrap(), Value::Str(Sds::from_str("test_value")));
    }

    #[test]
    fn test_get_non_existent_key() {
        let mut store = create_store();

        let get_command = GetCommand {
            key: "non_existent_key".to_string(),
        };

        let result = get_command.execute(&mut store);
        assert!(result.is_ok(), "GetCommand failed: {result:?}");

        assert_eq!(result.unwrap(), Value::Null);
    }

    #[test]
    fn test_setnx_key_not_exists() {
        let mut store = create_store();

        let setnx_cmd = SetNxCommand {
            key: "new_key".to_string(),
            value: Value::Str(Sds::from_str("new_value")),
        };

        let result = setnx_cmd.execute(&mut store);

        assert!(result.is_ok(), "SetNxCommand failed: {result:?}");
        assert_eq!(result.unwrap(), Value::Int(1));

        let get_cmd = GetCommand {
            key: "new_key".to_string(),
        };
        let get_result = get_cmd.execute(&mut store);
        assert!(get_result.is_ok(), "GetCommand failed: {get_result:?}");
        assert_eq!(get_result.unwrap(), Value::Str(Sds::from_str("new_value")));
    }

    #[test]
    fn test_setnx_key_exists() {
        let mut store = create_store();

        let set_cmd = SetNxCommand {
            key: "existing_key".to_string(),
            value: Value::Str(Sds::from_str("value")),
        };

        let _ = set_cmd.execute(&mut store);

        let setnx_cmd = SetNxCommand {
            key: "existing_key".to_string(),
            value: Value::Str(Sds::from_str("new_value")),
        };

        let result = setnx_cmd.execute(&mut store);

        assert!(result.is_ok(), "SetNxCommand failed: {result:?}");
        assert_eq!(result.unwrap(), Value::Int(0));

        let get_cmd = GetCommand {
            key: "existing_key".to_string(),
        };
        let get_result = get_cmd.execute(&mut store);
        assert!(get_result.is_ok(), "GetCommand failed: {get_result:?}");
        assert_eq!(get_result.unwrap(), Value::Str(Sds::from_str("value")));
    }

    #[test]
    fn test_mset() {
        let mut store = create_store();

        let mset_cmd = MSetCommand {
            entries: vec![
                ("key1".to_string(), Value::Str(Sds::from_str("value1"))),
                ("key2".to_string(), Value::Str(Sds::from_str("value2"))),
            ],
        };

        let result = mset_cmd.execute(&mut store);
        assert!(result.is_ok(), "MSetCommand failed: {result:?}");

        let get_cmd1 = GetCommand {
            key: "key1".to_string(),
        };

        let get_result1 = get_cmd1.execute(&mut store);
        assert!(get_result1.is_ok(), "GetCommand failed: {get_result1:?}");
        assert_eq!(get_result1.unwrap(), Value::Str(Sds::from_str("value1")));

        let get_cmd2 = GetCommand {
            key: "key2".to_string(),
        };

        let get_result2 = get_cmd2.execute(&mut store);
        assert!(get_result2.is_ok(), "GetCommand failed: {get_result2:?}");
        assert_eq!(get_result2.unwrap(), Value::Str(Sds::from_str("value2")));
    }

    #[test]
    fn test_mget() {
        let mut store = create_store();
        let mset_cmd = MSetCommand {
            entries: vec![
                ("key1".to_string(), Value::Str(Sds::from_str("value1"))),
                ("key2".to_string(), Value::Str(Sds::from_str("value2"))),
            ],
        };

        mset_cmd.execute(&mut store).unwrap();

        let mget_cmd = MGetCommand {
            keys: vec!["key1".to_string(), "key2".to_string()],
        };
        let result = mget_cmd.execute(&mut store);

        assert!(result.is_ok(), "MGetCommand failed: {result:?}");

        let Value::List(result_list) = result.unwrap() else {
            panic!("Expected Value::List, got something else");
        };
        let values: Vec<String> = result_list
            .into_iter()
            .map(|item| String::from_utf8_lossy(&item).to_string())
            .collect();

        assert_eq!(values, vec!["value1".to_string(), "value2".to_string()]);
    }

    #[test]
    fn test_str_len_command_existing_key() {
        let mut store = create_store();

        store
            .set(&Sds::from_str("anton"), Value::Str(Sds::from_str("hello")))
            .unwrap();

        let strlen_cmd = StrLenCommand {
            key: "anton".to_string(),
        };
        let result = strlen_cmd.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(5));
    }

    #[test]
    fn test_str_len_command_non_existing_key() {
        let mut store = create_store();
        let strlen_cmd = StrLenCommand {
            key: "none_existing_key".to_string(),
        };
        let result = strlen_cmd.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(0));
    }

    #[test]
    fn test_append_command_existing_key() {
        let mut store = create_store();

        store
            .set(&Sds::from_str("anton"), Value::Str(Sds::from_str("hello")))
            .unwrap();

        let command = AppendCommand {
            key: "anton".to_string(),
            value: " world".to_string(),
        };
        let result = command.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(11));
    }

    #[test]
    fn test_append_command_non_existing_key() {
        let mut store = create_store();
        let command = AppendCommand {
            key: "non_existing_key".to_string(),
            value: "hello".to_string(),
        };
        let result = command.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(5));
    }

    #[test]
    fn test_append_command_invalid_type() {
        let mut store = create_store();

        store.set(&Sds::from_str("test"), Value::Int(42)).unwrap();

        let cmd = AppendCommand {
            key: "test".to_string(),
            value: "oops".to_string(),
        };
        let result = cmd.execute(&mut store);

        assert!(matches!(result, Err(StoreError::InvalidType)));
    }

    #[test]
    fn test_append_empty_string() {
        let mut store = create_store();
        let cmd = AppendCommand {
            key: "empty".to_string(),
            value: String::new(),
        };

        assert_eq!(cmd.execute(&mut store).unwrap(), Value::Int(0));
    }

    #[test]
    fn test_get_range_command_existing_key() {
        let mut store = create_store();

        store
            .set(
                &Sds::from_str("anton"),
                Value::Str(Sds::from_str("hello world")),
            )
            .unwrap();

        let command = GetRangeCommand {
            key: "anton".to_string(),
            start: 0,
            end: 5,
        };
        let result = command.execute(&mut store).unwrap();

        assert_eq!(result, Value::Str(Sds::from_str("hello")));
    }

    #[test]
    fn test_get_range_command_non_existing_key() {
        let mut store = create_store();
        let command = GetRangeCommand {
            key: "non_existing_key".to_string(),
            start: 0,
            end: 5,
        };
        let result = command.execute(&mut store).unwrap();

        assert_eq!(result, Value::Null);
    }

    #[test]
    fn test_get_range_command_invalid_type() {
        let mut store = create_store();

        // Добавляем строку с числовым значением в хранилище
        store.set(&Sds::from_str("anton"), Value::Int(42)).unwrap();

        let command = GetRangeCommand {
            key: "anton".to_string(),
            start: 0,
            end: 5,
        };
        let result = command.execute(&mut store);

        // Проверяем, что результат - ошибка
        assert!(result.is_err(), "Expected error but got Ok");

        // Проверяем, что ошибка соответствует InvalidType
        if let Err(StoreError::InvalidType) = result {
            // Ожидаем ошибку InvalidType, так как значение для ключа `anton` не
            // является строкой
        } else {
            panic!("Expected InvalidType error, but got a different error");
        }
    }
}
