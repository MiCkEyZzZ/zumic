//! A small convenience wrapper around a storage engine.
//!
//! `DbContext` owns a [`StorageEngine`] and exposes a narrow set of commands
//! through a simple API. It is useful for tests and embedders that need to work
//! with an isolated in-memory database without going through the network layer.
//!
//! # Role in architecture
//!
//! `DbContext` is an **embedding/programmatic API** for direct engine access.
//! It is not the network protocol layer and not the canonical server command
//! parser. Server command semantics are defined in `src/command/*` and exposed
//! by protocol adapters (ZSP/text).

use crate::{InMemoryStore, Sds, StorageEngine, StoreResult, Value};

/// Provides a simplified interface for interacting with a storage engine.
pub struct DbContext {
    engine: StorageEngine,
}

#[allow(clippy::needless_pass_by_value)]
impl DbContext {
    /// Creates a new database context backed by an in-memory store.
    #[must_use]
    pub fn new_inmemory() -> Self {
        Self {
            engine: StorageEngine::Memory(InMemoryStore::new()),
        }
    }

    /// Stores a value under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot store the
    ///   value.
    pub fn set(
        &mut self,
        key: Sds,
        value: Value,
    ) -> StoreResult<()> {
        self.engine.set(&key, value)
    }

    /// Retrieves the value associated with the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot retrieve the
    ///   value.
    pub fn get(
        &self,
        key: Sds,
    ) -> StoreResult<Option<Value>> {
        self.engine.get(&key)
    }

    /// Deletes the value associated with the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot delete the
    ///   key.
    pub fn del(
        &mut self,
        key: Sds,
    ) -> StoreResult<bool> {
        self.engine.del(&key)
    }

    /// Adds members to the set stored under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot update the
    ///   set.
    pub fn sadd(
        &mut self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.engine.sadd(key, members)
    }

    /// Removes members from the set stored under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot update the
    ///   set.
    pub fn srem(
        &mut self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.engine.srem(key, members)
    }

    /// Checks whether the specified member belongs to the set stored under the
    /// key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot check
    ///   membership.
    pub fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool> {
        self.engine.sismember(key, member)
    }

    /// Retrieves all members of the set stored under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot retrieve the
    ///   set.
    pub fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>> {
        self.engine.smembers(key)
    }

    /// Returns the number of members in the set stored under the specified key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot retrieve the
    ///   set size.
    pub fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize> {
        self.engine.scard(key)
    }

    /// Retrieves one or more random members from the set stored under the key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot retrieve
    ///   members.
    pub fn srandmember(
        &mut self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        self.engine.srandmember(key, count)
    }

    /// Removes and returns one or more random members from the set stored under
    /// the key.
    ///
    /// # Errors
    ///
    /// - Returns an error if the underlying storage engine cannot remove
    ///   members.
    pub fn spop(
        &mut self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        self.engine.spop(key, count)
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Value;

    #[test]
    fn test_set_get_del() {
        let mut ctx = DbContext::new_inmemory();
        let key = Sds::from(b"foo" as &[u8]);
        let val = Value::Str(Sds::from(b"bar" as &[u8]));
        let set_result = ctx.set(key.clone(), val.clone());

        assert!(set_result.is_ok());

        let get_result = ctx.get(key.clone());

        assert!(get_result.is_ok());
        assert_eq!(get_result.unwrap(), Some(val.clone()));

        let del_result = ctx.del(key.clone());

        assert!(del_result.is_ok());
        assert!(del_result.unwrap());

        let get_after_del = ctx.get(key.clone());

        assert!(get_after_del.is_ok());
        assert_eq!(get_after_del.unwrap(), None);
    }
}
