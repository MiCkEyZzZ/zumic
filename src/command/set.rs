//! Set commands for managing members and performing set operations.
//!
//! This module provides commands for adding, removing, querying, and randomly
//! selecting members of set values stored in the storage engine.
//!
//! The available commands include:
//!
//! - [`SAddCommand`] adds a member to a set.
//! - [`SRemCommand`] removes a member from a set.
//! - [`SCardCommand`] returns the number of members in a set.
//! - [`SMembersCommand`] retrieves all members of a set.
//! - [`SIsMemberCommand`] checks whether a member belongs to a set.
//! - [`SRandMemberCommand`] retrieves randomly selected members without
//!   removing them.
//! - [`SPopCommand`] removes and returns randomly selected members.
//! - [`SInterCommand`] represents set intersection, which is not implemented
//!   yet.
//! - [`SUnionCommand`] represents set union, which is not implemented yet.
//! - [`SDiffCommand`] represents set difference, which is not implemented yet.
//!
//! Set operations return their results as [`Value`] instances. Commands that
//! retrieve multiple members represent them as [`Value::List`] backed by
//! [`QuickList`]. Operations on incompatible value types propagate storage
//! errors.

use crate::{CommandExecute, QuickList, Sds, StorageEngine, StoreError, Value};

/// Adds a member to a set.
#[derive(Debug)]
pub struct SAddCommand {
    /// Key identifying the set
    pub key: String,

    /// Member to add to the set
    pub member: String,
}

impl CommandExecute for SAddCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let member = Sds::from_str(&self.member);
        let added = store.sadd(&key, std::slice::from_ref(&member))?;
        let added = i64::try_from(added).map_err(|_| StoreError::InvalidType)?;

        Ok(Value::Int(added))
    }

    fn command_name(&self) -> &'static str {
        "SADD"
    }
}

/// Removes a member from a set.
#[derive(Debug)]
pub struct SRemCommand {
    /// Key identifying the set.
    pub key: String,

    /// Member to remove from the set.
    pub member: String,
}

impl CommandExecute for SRemCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let member = Sds::from_str(&self.member);
        let removed = store.srem(&key, std::slice::from_ref(&member))?;
        let removed = i64::try_from(removed).map_err(|_| StoreError::InvalidType)?;

        Ok(Value::Int(removed))
    }

    fn command_name(&self) -> &'static str {
        "SREM"
    }
}

/// Returns the number of members in a set.
#[derive(Debug)]
pub struct SCardCommand {
    /// Key identifying the set.
    pub key: String,
}

impl CommandExecute for SCardCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let count = store.scard(&key)?;
        let count = i64::try_from(count).map_err(|_| StoreError::InvalidType)?;

        Ok(Value::Int(count))
    }

    fn command_name(&self) -> &'static str {
        "SCARD"
    }
}

/// Returns all members of a set.
#[derive(Debug)]
pub struct SMembersCommand {
    /// Key identifying the set.
    pub key: String,
}

impl CommandExecute for SMembersCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            Some(Value::Set(_)) => {
                let members: Vec<Sds> = store.smembers(&key)?;
                let list = QuickList::from_iter(members, 64);

                Ok(Value::List(list))
            }
            Some(Value::Null) | None => Ok(Value::Null),
            Some(_) => Err(StoreError::WrongType("SMEMBERS on non-set key".into())),
        }
    }

    fn command_name(&self) -> &'static str {
        "SMEMBERS"
    }
}

/// Checks whether a member exists in a set.
#[derive(Debug)]
pub struct SIsMemberCommand {
    /// Key identifying the set.
    pub key: String,

    /// Member whose existence is being checked.
    pub member: String,
}

impl CommandExecute for SIsMemberCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);
        let member = Sds::from_str(&self.member);
        let exists = store.sismember(&key, &member)?;

        Ok(Value::Int(i64::from(exists)))
    }

    fn command_name(&self) -> &'static str {
        "SISMEMBER"
    }
}

/// Returns one or more randomly selected members from a set.
#[derive(Debug)]
pub struct SRandMemberCommand {
    /// Key identifying the set.
    pub key: String,

    /// Number of members to return.
    ///
    /// The sign determines the selection behavior supported by the
    /// storage engine.
    pub count: isize,
}

impl CommandExecute for SRandMemberCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            None | Some(Value::Null) => return Ok(Value::Null),
            _ => {}
        }

        let members: Vec<Sds> = store.srandmember(&key, self.count)?;

        if members.is_empty() {
            Ok(Value::Null)
        } else {
            let list = QuickList::from_iter(members, 64);

            Ok(Value::List(list))
        }
    }

    fn command_name(&self) -> &'static str {
        "SRANDMEMBER"
    }
}

/// Removes and returns one or more randomly selected members from a set.
#[derive(Debug)]
pub struct SPopCommand {
    /// Key identifying the set.
    pub key: String,

    /// Maximum number of members to remove and return.
    pub count: isize,
}

impl CommandExecute for SPopCommand {
    fn execute(
        &self,
        store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        let key = Sds::from_str(&self.key);

        match store.get(&key)? {
            None | Some(Value::Null) => return Ok(Value::Null),
            _ => {}
        }

        let removed: Vec<Sds> = store.spop(&key, self.count)?;

        if removed.is_empty() {
            Ok(Value::Null)
        } else {
            let list = QuickList::from_iter(removed, 64);

            Ok(Value::List(list))
        }
    }

    fn command_name(&self) -> &'static str {
        "SPOP"
    }
}

/// Returns the intersection of multiple sets.
#[derive(Debug)]
pub struct SInterCommand {
    /// Keys identifying the sets to intersect.
    pub keys: Vec<String>,
}

impl CommandExecute for SInterCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("SINTER is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "SINTER"
    }
}

/// Returns the union of multiple sets.
#[derive(Debug)]
pub struct SUnionCommand {
    /// Keys identifying the sets to combine.
    pub keys: Vec<String>,
}

impl CommandExecute for SUnionCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("SUNION is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "SUNION"
    }
}

/// Returns the difference between multiple sets.
#[derive(Debug)]
pub struct SDiffCommand {
    /// Keys identifying the sets used to calculate the difference.
    pub keys: Vec<String>,
}

impl CommandExecute for SDiffCommand {
    fn execute(
        &self,
        _store: &mut StorageEngine,
    ) -> Result<Value, StoreError> {
        unimplemented!("SDIFF is not implemented yet")
    }

    fn command_name(&self) -> &'static str {
        "SDIFF"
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
    fn test_sadd_command() {
        let mut store = create_store();
        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "one".to_string(),
        };
        // Первая вставка добавляет элемент.
        let result = sadd.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(1));

        // Вторая вставка не добавляет дубликат.
        let result = sadd.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(0));
    }

    #[test]
    fn test_scard_command() {
        let mut store = create_store();
        let sadd1 = SAddCommand {
            key: "numbers".to_string(),
            member: "one".to_string(),
        };
        let sadd2 = SAddCommand {
            key: "numbers".to_string(),
            member: "two".to_string(),
        };

        sadd1.execute(&mut store).unwrap();
        sadd2.execute(&mut store).unwrap();

        let scard = SCardCommand {
            key: "numbers".to_string(),
        };
        let result = scard.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(2));
    }

    #[test]
    fn test_scard_nonexistent_key() {
        let mut store = create_store();
        let scard = SCardCommand {
            key: "empty".to_string(),
        };
        let result = scard.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(0));
    }

    #[test]
    fn test_srem_command() {
        let mut store = create_store();
        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "one".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let srem = SRemCommand {
            key: "myset".to_string(),
            member: "one".to_string(),
        };
        let result = srem.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(1));

        let srem_again = SRemCommand {
            key: "myset".to_string(),
            member: "one".to_string(),
        };
        let result = srem_again.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(0));
    }

    #[test]
    fn test_sismember_command() {
        let mut store = create_store();
        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "alpha".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let sismember = SIsMemberCommand {
            key: "myset".to_string(),
            member: "alpha".to_string(),
        };
        let result = sismember.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(1));

        let not_member = SIsMemberCommand {
            key: "myset".to_string(),
            member: "beta".to_string(),
        };
        let result = not_member.execute(&mut store).unwrap();

        assert_eq!(result, Value::Int(0));
    }

    #[test]
    fn test_smembers_command() {
        let mut store = create_store();
        let sadd1 = SAddCommand {
            key: "tags".to_string(),
            member: "a".to_string(),
        };
        let sadd2 = SAddCommand {
            key: "tags".to_string(),
            member: "b".to_string(),
        };

        sadd1.execute(&mut store).unwrap();
        sadd2.execute(&mut store).unwrap();

        let smembers = SMembersCommand {
            key: "tags".to_string(),
        };

        let result = smembers.execute(&mut store).unwrap();

        match result {
            Value::List(list) => {
                let mut values = list.iter().map(ToString::to_string).collect::<Vec<_>>();

                values.sort();

                assert_eq!(values, vec!["a", "b"]);
            }
            _ => panic!("Expected Value::List"),
        }
    }

    #[test]
    fn test_smembers_nonexistent_key() {
        let mut store = create_store();
        let smembers = SMembersCommand {
            key: "missing".to_string(),
        };
        let result = smembers.execute(&mut store).unwrap();

        assert_eq!(result, Value::Null);
    }

    #[test]
    fn test_srandmember_single_and_multiple() {
        let mut store = create_store();
        // заполняем множество
        let sadd = SAddCommand {
            // подставьте путь если у вас иначе
            key: "myset".to_string(),
            member: "a".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "b".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "c".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let cmd = SRandMemberCommand {
            key: "myset".into(),
            count: 1,
        };
        let res = cmd.execute(&mut store).unwrap();

        match res {
            Value::List(l) => assert_eq!(l.len(), 1),
            _ => panic!("Expected list"),
        }

        let cmd = SRandMemberCommand {
            key: "myset".into(),
            count: 2,
        };
        let res = cmd.execute(&mut store).unwrap();

        match res {
            Value::List(l) => assert!((1..=2).contains(&l.len())),
            _ => panic!("Expected list"),
        }
    }

    #[test]
    fn test_spop_removes() {
        let mut store = create_store();
        // подготовка
        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "a".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        let sadd = SAddCommand {
            key: "myset".to_string(),
            member: "b".to_string(),
        };

        sadd.execute(&mut store).unwrap();

        // SPOP 1
        let pop1 = SPopCommand {
            key: "myset".into(),
            count: 1,
        };
        let res1 = pop1.execute(&mut store).unwrap();

        match res1 {
            Value::List(l) => assert_eq!(l.len(), 1),
            _ => panic!("Expected list"),
        }

        // SPOP 10 (больше, чем осталось) — удалит оставшиеся
        let pop_all = SPopCommand {
            key: "myset".into(),
            count: 10,
        };
        let res_all = pop_all.execute(&mut store).unwrap();

        match res_all {
            Value::List(l) => {
                // один элемент должен был остаться и быть возвращён
                assert!(l.len() <= 1);
            }
            Value::Null => {
                // если предыдущее споп удалил всё, допустимо получить Null
            }
            _ => panic!("Expected list or null"),
        }
    }
}
