//! Floating-point commands for manipulating numeric values in the storage
//! engine.
//!
//! This module provides commands for incrementing, decrementing, and setting
//! floating-point values associated with storage keys.
//!
//! The available commands are:
//!
//! - [`IncrByFloatCommand`] adds a specified amount to an existing value, or
//!   initializes the key with that amount if it does not exist.
//! - [`DecrByFloatCommand`] subtracts a specified amount from an existing
//!   value, or initializes the key with the negated amount if it does not
//!   exist.
//! - [`SetFloatCommand`] stores a floating-point value under the specified key.
//!
//! All commands implement [`CommandExecute`] and return the resulting
//! floating-point value as a [`Value`]. Existing values of other types
//! cause a [`StoreError::InvalidType`] error.

use crate::{CommandExecute, Sds, StorageEngine, StoreError, Value};

/// Increases a floating-point value stored under a key by the specified amount.
#[derive(Debug)]
pub struct IncrByFloatCommand {
    /// Key identifying the value in the storage engine
    pub key: String,

    /// Amount to add to the current value
    pub increment: f64,
}

impl CommandExecute for IncrByFloatCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key_bytes = Sds::from_str(&self.key);

        match store.get(&key_bytes)? {
            Some(Value::Float(current)) => {
                let new_value = current + self.increment;
                store.set(&key_bytes, Value::Float(new_value))?;
                Ok(Value::Float(new_value))
            }
            Some(_) => Err(StoreError::InvalidType),
            None => {
                store.set(&key_bytes, Value::Float(self.increment))?;
                Ok(Value::Float(self.increment))
            }
        }
    }

    fn command_name(&self) -> &'static str {
        "INCRBYFLOAT"
    }
}

/// Decreases a floating-point value stored under a key by the specified amount.
#[derive(Debug)]
pub struct DecrByFloatCommand {
    /// Key identifying the value in the storage engine
    pub key: String,

    /// Amount to subtract from the current value
    pub decrement: f64,
}

impl CommandExecute for DecrByFloatCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key_bytes = Sds::from_str(&self.key);

        match store.get(&key_bytes)? {
            Some(Value::Float(current)) => {
                let new_value = current - self.decrement;
                store.set(&key_bytes, Value::Float(new_value))?;
                Ok(Value::Float(new_value))
            }
            Some(_) => Err(StoreError::InvalidType),
            None => {
                store.set(&key_bytes, Value::Float(-self.decrement))?;
                Ok(Value::Float(-self.decrement))
            }
        }
    }

    fn command_name(&self) -> &'static str {
        "DECRBYFLOAT"
    }
}

/// Stores a floating-point value under the specified key.
#[derive(Debug)]
pub struct SetFloatCommand {
    /// Key under which the value is stored
    pub key: String,

    /// Floating-point value to store
    pub value: f64,
}

impl CommandExecute for SetFloatCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key_bytes = Sds::from_str(&self.key);
        store.set(&key_bytes, Value::Float(self.value))?;
        Ok(Value::Float(self.value))
    }

    fn command_name(&self) -> &'static str {
        "SETFLOAT"
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InMemoryStore;

    #[test]
    fn test_incr_by_float() {
        let mut store = StorageEngine::Memory(InMemoryStore::new());
        store
            .set(&Sds::from_str("key1"), Value::Float(10.0))
            .unwrap();

        let cmd = IncrByFloatCommand {
            key: "key1".to_string(),
            increment: 5.5,
        };
        let result = cmd.execute(&mut store);
        assert_eq!(result.unwrap(), Value::Float(15.5));
    }

    #[test]
    fn test_decr_by_float() {
        let mut store = StorageEngine::Memory(InMemoryStore::new());
        store
            .set(&Sds::from_str("key1"), Value::Float(10.0))
            .unwrap();

        let cmd = DecrByFloatCommand {
            key: "key1".to_string(),
            decrement: 3.5,
        };
        let result = cmd.execute(&mut store);
        assert_eq!(result.unwrap(), Value::Float(6.5));
    }

    #[test]
    fn test_set_float() {
        let mut store = StorageEngine::Memory(InMemoryStore::new());

        let cmd = SetFloatCommand {
            key: "key1".to_string(),
            value: 20.5,
        };
        let result = cmd.execute(&mut store);
        assert_eq!(result.unwrap(), Value::Float(20.5));
    }
}
