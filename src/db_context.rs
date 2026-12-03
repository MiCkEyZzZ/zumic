//! A small convenience wrapper around a storage engine.
//!
//! `DbContext` owns a [`StorageEngine`] and exposes a narrow set of commands
//! through a simple API. It is useful for tests and embedders that want to work
//! with an isolated in-memory database without going through the network layer.

use crate::{InMemoryStore, Sds, StorageEngine, StoreResult, Value};

pub struct DbContext {
    engine: StorageEngine,
}

impl DbContext {
    /// Создаёт новый контекст на основе движка памяти.
    #[must_use]
    pub fn new_inmemory() -> Self {
        Self {
            engine: StorageEngine::Memory(InMemoryStore::new()),
        }
    }
    /// Делегирует `SET key value`.
    ///
    /// # Errors
    pub fn set(
        &mut self,
        key: Sds,
        value: Value,
    ) -> StoreResult<()> {
        self.engine.set(&key, value)
    }
    /// Делегируем `GET key`.
    ///
    /// # Errors
    pub fn get(
        &self,
        key: Sds,
    ) -> StoreResult<Option<Value>> {
        self.engine.get(&key)
    }
    /// Делегируем `DEL key`.
    ///
    /// # Errors
    pub fn del(
        &mut self,
        key: Sds,
    ) -> StoreResult<bool> {
        self.engine.del(&key)
    }
    /// Добавляет элементы в множество `SADD`
    ///
    /// # Errors
    pub fn sadd(
        &mut self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.engine.sadd(key, members)
    }
    /// Удаляет элементы из множества `SREM`
    ///
    /// # Errors
    pub fn srem(
        &mut self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.engine.srem(key, members)
    }
    /// Проверяет, есть ли элемент в множестве `SISMEMBER`
    ///
    /// # Errors
    pub fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool> {
        self.engine.sismember(key, member)
    }
    /// Возвращает все элементы множества `SMEMBERS`
    ///
    /// # Errors
    pub fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>> {
        self.engine.smembers(key)
    }
    /// Возвращает количество элементов во множестве `SCARD`
    ///
    /// # Errors
    pub fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize> {
        self.engine.scard(key)
    }
    /// Возвращает случайный элемент из множества `SRANDMEMBER`
    ///
    /// # Errors
    pub fn srandmember(
        &mut self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        self.engine.srandmember(key, count)
    }
    /// Удаляет и возвращает случайный элемент из множества `SPOP`
    ///
    /// # Errors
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
