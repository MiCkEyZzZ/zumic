//! Storage trait abstractions.
//!
//! [`Storage`] defines the core key-value interface, [`AsyncStorage`] its
//! asynchronous variant, and [`SessionStorage`] the session persistence
//! interface used by the authentication subsystem.

use async_trait::async_trait;
use zumic_error::SessionError;

use crate::{
    auth::session::{SessionData, SessionId},
    GeoPoint, Sds, StoreResult, Value,
};

/// Core key-value storage interface.
pub trait Storage {
    /// Sets the value for a key.
    ///
    /// # Errors
    fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()>;

    /// Returns the value for a key, or `None` if it does not exist.
    ///
    /// # Errors
    fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>>;

    /// Removes a key from the store.
    ///
    /// # Errors
    fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool>;

    /// Increments the integer value stored at `key` by one.
    ///
    /// # Errors
    fn incr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64>;

    /// Increments the integer value stored at `key` by `delta`.
    ///
    /// # Errors
    fn incrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64>;

    /// Decrements the integer value stored at `key` by one.
    ///
    /// # Errors
    fn decr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64>;

    /// Decrements the integer value stored at `key` by `delta`.
    ///
    /// # Errors
    fn decrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64>;

    /// Sets multiple key-value pairs in one operation.
    ///
    /// # Errors
    fn mset(
        &self,
        entries: Vec<(&Sds, Value)>,
    ) -> StoreResult<()>;

    /// Returns the values for a list of keys.
    ///
    /// # Errors
    fn mget(
        &self,
        keys: &[&Sds],
    ) -> StoreResult<Vec<Option<Value>>>;

    /// Renames a key.
    ///
    /// # Errors
    fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()>;

    /// Renames a key only if the target key does not exist.
    ///
    /// Returns `true` if the rename succeeded, or `false` if the target key
    /// already exists.
    ///
    /// # Errors
    fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool>;

    /// Removes all keys from the store.
    ///
    /// # Errors
    fn flushdb(&self) -> StoreResult<()>;

    /// Returns the number of keys in the store.
    ///
    /// # Errors
    fn dbsize(&self) -> StoreResult<usize>;

    /// Returns an approximate number of bytes used by stored data.
    ///
    /// The default implementation reports zero; backends that can cheaply
    /// estimate their footprint should override it.
    fn used_memory(&self) -> usize {
        0
    }

    /// Persists the store state to disk (for persistent backends).
    ///
    /// # Errors
    fn save(&self) -> StoreResult<()>;

    /// Adds a point to a geo set.
    ///
    /// # Errors
    fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool>;

    /// Returns the distance between two members of a geo set.
    ///
    /// # Errors
    fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>>;

    /// Returns a member's coordinates, or `None`.
    ///
    /// # Errors
    fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>>;

    /// Searches within a radius around arbitrary coordinates.
    ///
    /// # Errors
    fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// Searches within a radius around an existing member.
    ///
    /// # Errors
    fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// Adds members to the set stored at `key`.
    ///
    /// # Errors
    fn sadd(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize>;

    /// Returns all members of the set stored at `key`.
    ///
    /// # Errors
    fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>>;

    /// Returns the cardinality of the set stored at `key`.
    ///
    /// # Errors
    fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize>;

    /// Returns `true` if `member` belongs to the set stored at `key`.
    ///
    /// # Errors
    fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool>;

    /// Removes members from the set stored at `key`.
    ///
    /// # Errors
    fn srem(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize>;

    /// Returns one or more random members from the set stored at `key`.
    ///
    /// # Errors
    fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;

    /// Removes and returns one or more random members from the set stored at
    /// `key`.
    ///
    /// # Errors
    fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
}

/// Asynchronous key-value storage interface.
#[async_trait]
pub trait AsyncStorage: Send + Sync + 'static {
    /// Sets the value for a key.
    async fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()>;

    /// Returns the value for a key, or `None` if it does not exist.
    async fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>>;

    /// Removes a key from the store.
    async fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool>;

    /// Sets multiple key-value pairs in one operation.
    async fn mset(
        &self,
        entries: Vec<(Sds, Value)>,
    ) -> StoreResult<()>;

    /// Returns the values for a list of keys.
    async fn mget(
        &self,
        keys: Vec<Sds>,
    ) -> StoreResult<Vec<Option<Value>>>;

    /// Renames a key.
    async fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()>;

    /// Renames a key only if the target key does not exist.
    async fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool>;

    /// Removes all keys from the store.
    async fn flushdb(&self) -> StoreResult<()>;

    /// Returns the number of keys in the store.
    async fn dbsize(&self) -> StoreResult<usize>;

    /// Persists the store state to disk (for persistent backends).
    async fn save(&self) -> StoreResult<()>;

    // Geo methods.
    /// Adds a point to a geo set.
    async fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool>;

    /// Returns the distance between two members of a geo set.
    async fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>>;

    /// Returns a member's coordinates, or `None`.
    async fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>>;

    /// Searches within a radius around arbitrary coordinates.
    async fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// Searches within a radius around an existing member.
    async fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>>;

    /// Adds members to the set stored at `key`.
    async fn sadd(
        &self,
        key: &Sds,
        members: Vec<Sds>,
    ) -> StoreResult<usize>;
    /// Returns all members of the set stored at `key`.
    async fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>>;
    /// Returns the cardinality of the set stored at `key`.
    async fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize>;
    /// Returns `true` if `member` belongs to the set stored at `key`.
    async fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool>;
    /// Removes members from the set stored at `key`.
    async fn srem(
        &self,
        key: &Sds,
        members: Vec<Sds>,
    ) -> StoreResult<usize>;
    /// Returns one or more random members from the set stored at `key`.
    async fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
    /// Removes and returns one or more random members from the set stored at
    /// `key`.
    async fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>>;
}

/// Session persistence interface.
pub trait SessionStorage: Send + Sync {
    /// Stores a session.
    ///
    /// # Errors
    fn insert_session(
        &self,
        id: SessionId,
        data: SessionData,
    ) -> Result<(), SessionError>;

    /// Returns a session by id.
    fn get_session(
        &self,
        id: &SessionId,
    ) -> Option<SessionData>;

    /// Removes a session by id.
    fn remove_session(
        &self,
        id: &SessionId,
    ) -> Option<SessionData>;

    /// Applies `f` to a session and returns its result.
    ///
    /// # Errors
    fn with_session<R>(
        &self,
        id: &SessionId,
        f: impl FnOnce(&mut SessionData) -> R,
    ) -> Result<R, SessionError>;

    /// Returns all sessions for a user.
    fn get_user_sessions(
        &self,
        username: &str,
    ) -> Vec<(SessionId, SessionData)>;

    /// Removes all sessions for a user and returns the count.
    fn remove_user_sessions(
        &self,
        username: &str,
    ) -> usize;

    /// Removes expired sessions and returns the count.
    fn cleanup_expired(&self) -> usize;

    /// Returns the total number of sessions.
    fn len_session(&self) -> usize;

    /// Returns `true` if the store contains no sessions.
    fn is_empty(&self) -> bool {
        self.len_session() == 0
    }
}
