//! High-level storage engine facade.
//!
//! [`StorageEngine`] dispatches storage operations to an in-memory, cluster,
//! or persistent backend, and [`GeoCoord`] holds geographic coordinates.

use super::{InMemoryStore, InPersistentStore};
use crate::{
    config::settings::{StorageConfig, StorageType},
    engine::cluster::InClusterStore,
    GeoPoint, Sds, Storage, StoreResult, Value,
};

/// Geographic coordinate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeoCoord {
    /// Longitude in degrees.
    pub longitude: f64,

    /// Latitude in degrees.
    pub latitude: f64,
}

/// Storage engine variants.
///
/// Represents an in-memory, clustered, or persistent (disk-backed) store.
#[allow(clippy::large_enum_variant)]
pub enum StorageEngine {
    /// In-memory store.
    Memory(InMemoryStore),

    /// Distributed cluster store.
    Cluster(InClusterStore),

    /// Persistent disk-backed store.
    Persistent(InPersistentStore),
}

impl StorageEngine {
    /// Sets the value for a key in the selected backend.
    ///
    /// # Errors
    pub fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()> {
        match self {
            StorageEngine::Memory(store) => store.set(key, value),
            StorageEngine::Cluster(store) => store.set(key, value),
            StorageEngine::Persistent(store) => store.set(key, value),
        }
    }

    /// Returns the value for a key.
    ///
    /// # Errors
    pub fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>> {
        match self {
            StorageEngine::Memory(store) => store.get(key),
            StorageEngine::Cluster(store) => store.get(key),
            StorageEngine::Persistent(store) => store.get(key),
        }
    }

    /// Removes a key from the store.
    ///
    /// # Errors
    pub fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool> {
        match self {
            StorageEngine::Memory(store) => store.del(key),
            StorageEngine::Cluster(store) => store.del(key),
            StorageEngine::Persistent(store) => store.del(key),
        }
    }

    /// Increments the integer value stored at `key` by one.
    ///
    /// # Errors
    pub fn incr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        match self {
            StorageEngine::Memory(store) => store.incr(key),
            StorageEngine::Cluster(store) => store.incr(key),
            StorageEngine::Persistent(store) => store.incr(key),
        }
    }

    /// Increments the integer value stored at `key` by `delta`.
    ///
    /// # Errors
    pub fn incrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        match self {
            StorageEngine::Memory(store) => store.incrby(key, delta),
            StorageEngine::Cluster(store) => store.incrby(key, delta),
            StorageEngine::Persistent(store) => store.incrby(key, delta),
        }
    }

    /// Decrements the integer value stored at `key` by one.
    ///
    /// # Errors
    pub fn decr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        match self {
            StorageEngine::Memory(store) => store.decr(key),
            StorageEngine::Cluster(store) => store.decr(key),
            StorageEngine::Persistent(store) => store.decr(key),
        }
    }

    /// Decrements the integer value stored at `key` by `delta`.
    ///
    /// # Errors
    pub fn decrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        match self {
            StorageEngine::Memory(store) => store.decrby(key, delta),
            StorageEngine::Cluster(store) => store.decrby(key, delta),
            StorageEngine::Persistent(store) => store.decrby(key, delta),
        }
    }

    /// Sets multiple key-value pairs in one operation.
    ///
    /// # Errors
    pub fn mset(
        &self,
        entries: Vec<(&Sds, Value)>,
    ) -> StoreResult<()> {
        match self {
            StorageEngine::Memory(store) => store.mset(entries),
            StorageEngine::Cluster(store) => store.mset(entries),
            StorageEngine::Persistent(store) => store.mset(entries),
        }
    }

    /// Returns the values for a list of keys.
    ///
    /// # Errors
    pub fn mget(
        &self,
        keys: &[&Sds],
    ) -> StoreResult<Vec<Option<Value>>> {
        match self {
            StorageEngine::Memory(store) => store.mget(keys),
            StorageEngine::Cluster(store) => store.mget(keys),
            StorageEngine::Persistent(store) => store.mget(keys),
        }
    }

    /// Renames the key `from` to `to`.
    ///
    /// # Errors
    pub fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()> {
        match self {
            StorageEngine::Memory(store) => store.rename(from, to),
            StorageEngine::Cluster(store) => store.rename(from, to),
            StorageEngine::Persistent(store) => store.rename(from, to),
        }
    }

    /// Renames the key `from` to `to` only if `to` does not exist.
    ///
    /// # Errors
    pub fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool> {
        match self {
            StorageEngine::Memory(store) => store.renamenx(from, to),
            StorageEngine::Cluster(store) => store.renamenx(from, to),
            StorageEngine::Persistent(store) => store.renamenx(from, to),
        }
    }

    /// Removes all keys from the store.
    ///
    /// # Errors
    pub fn flushdb(&self) -> StoreResult<()> {
        match self {
            StorageEngine::Memory(store) => store.flushdb(),
            StorageEngine::Cluster(store) => store.flushdb(),
            StorageEngine::Persistent(store) => store.flushdb(),
        }
    }

    /// Initializes a storage engine from configuration.
    ///
    /// # Panics
    ///
    /// Panics if cluster or persistent initialization is not implemented.
    #[must_use]
    pub fn initialize(config: &StorageConfig) -> Self {
        match &config.storage_type {
            StorageType::Memory => Self::Memory(InMemoryStore::new()),
            StorageType::Cluster => todo!("Cluster store initialization"),
            StorageType::Persistent => todo!("Persistent store initialization"),
        }
    }

    /// Returns the underlying store as a [`Storage`] trait object.
    pub fn get_store(&self) -> &dyn Storage {
        match self {
            Self::Memory(store) => store,
            Self::Cluster(store) => store,
            Self::Persistent(store) => store,
        }
    }

    /// Returns the underlying store as a mutable [`Storage`] trait object.
    pub fn get_store_mut(&mut self) -> &mut dyn Storage {
        match self {
            Self::Memory(store) => store,
            Self::Cluster(store) => store,
            Self::Persistent(store) => store,
        }
    }

    /// Adds a point `(lon, lat)` named `member` to the geo set at `key`.
    ///
    /// # Errors
    pub fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool> {
        match self {
            StorageEngine::Memory(store) => store.geo_add(key, lon, lat, member),
            StorageEngine::Cluster(store) => store.geo_add(key, lon, lat, member),
            StorageEngine::Persistent(store) => store.geo_add(key, lon, lat, member),
        }
    }

    /// Returns the distance between `member1` and `member2` in `unit`:
    /// `"m"`, `"km"`, `"mi"`, or `"ft"`.
    ///
    /// # Errors
    pub fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>> {
        match self {
            StorageEngine::Memory(store) => store.geo_dist(key, member1, member2, unit),
            StorageEngine::Cluster(store) => store.geo_dist(key, member1, member2, unit),
            StorageEngine::Persistent(store) => store.geo_dist(key, member1, member2, unit),
        }
    }

    /// Returns the coordinates `(lon, lat)` of `member`, or `Ok(None)` if it
    /// is absent.
    ///
    /// # Errors
    pub fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>> {
        match self {
            StorageEngine::Memory(store) => store.geo_pos(key, member),
            StorageEngine::Cluster(store) => store.geo_pos(key, member),
            StorageEngine::Persistent(store) => store.geo_pos(key, member),
        }
    }

    /// Returns all members within `radius` of the coordinate `(lon, lat)`.
    ///
    /// # Errors
    pub fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        match self {
            StorageEngine::Memory(store) => store.geo_radius_by_member(key, member, radius, unit),
            StorageEngine::Cluster(store) => store.geo_radius_by_member(key, member, radius, unit),
            StorageEngine::Persistent(store) => {
                store.geo_radius_by_member(key, member, radius, unit)
            }
        }
    }

    /// Returns all members within `radius` of an existing `member`.
    ///
    /// # Errors
    pub fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        match self {
            StorageEngine::Memory(store) => store.geo_radius(key, lon, lat, radius, unit),
            StorageEngine::Cluster(store) => store.geo_radius(key, lon, lat, radius, unit),
            StorageEngine::Persistent(store) => store.geo_radius(key, lon, lat, radius, unit),
        }
    }

    /// Adds members to the set stored at `key`.
    ///
    /// # Errors
    pub fn sadd(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        match self {
            StorageEngine::Memory(store) => store.sadd(key, members),
            StorageEngine::Cluster(store) => store.sadd(key, members),
            StorageEngine::Persistent(store) => store.sadd(key, members),
        }
    }

    /// Returns all members of the set stored at `key`.
    ///
    /// # Errors
    pub fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>> {
        match self {
            StorageEngine::Memory(store) => store.smembers(key),
            StorageEngine::Cluster(store) => store.smembers(key),
            StorageEngine::Persistent(store) => store.smembers(key),
        }
    }

    /// Returns the cardinality of the set stored at `key`.
    ///
    /// # Errors
    pub fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize> {
        match self {
            StorageEngine::Memory(store) => store.scard(key),
            StorageEngine::Cluster(store) => store.scard(key),
            StorageEngine::Persistent(store) => store.scard(key),
        }
    }

    /// Returns `true` if `member` belongs to the set stored at `key`.
    ///
    /// # Errors
    pub fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool> {
        match self {
            StorageEngine::Memory(store) => store.sismember(key, member),
            StorageEngine::Cluster(store) => store.sismember(key, member),
            StorageEngine::Persistent(store) => store.sismember(key, member),
        }
    }

    /// Removes members from the set stored at `key`.
    ///
    /// # Errors
    pub fn srem(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        match self {
            StorageEngine::Memory(store) => store.srem(key, members),
            StorageEngine::Cluster(store) => store.srem(key, members),
            StorageEngine::Persistent(store) => store.srem(key, members),
        }
    }

    /// Returns one or more random members from the set stored at `key`.
    ///
    /// # Errors
    pub fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        match self {
            StorageEngine::Memory(store) => store.srandmember(key, count),
            StorageEngine::Cluster(store) => store.srandmember(key, count),
            StorageEngine::Persistent(store) => store.srandmember(key, count),
        }
    }

    /// Removes and returns one or more random members from the set stored at
    /// `key`.
    ///
    /// # Errors
    pub fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        match self {
            StorageEngine::Memory(store) => store.spop(key, count),
            StorageEngine::Cluster(store) => store.spop(key, count),
            StorageEngine::Persistent(store) => store.spop(key, count),
        }
    }

    /// Returns the number of keys in the store.
    ///
    /// # Errors
    pub fn dbsize(&self) -> StoreResult<usize> {
        match self {
            StorageEngine::Memory(store) => store.dbsize(),
            StorageEngine::Cluster(store) => store.dbsize(),
            StorageEngine::Persistent(store) => store.dbsize(),
        }
    }

    /// Returns an approximate number of bytes used by stored data.
    #[must_use]
    pub fn used_memory(&self) -> usize {
        match self {
            StorageEngine::Memory(store) => Storage::used_memory(store),
            StorageEngine::Cluster(store) => Storage::used_memory(store),
            StorageEngine::Persistent(store) => Storage::used_memory(store),
        }
    }

    /// Persists the store state to disk (for persistent backends).
    ///
    /// # Errors
    pub fn save(&self) -> StoreResult<()> {
        match self {
            StorageEngine::Memory(store) => store.save(),
            StorageEngine::Cluster(store) => store.save(),
            StorageEngine::Persistent(store) => store.save(),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;

    fn key(data: &str) -> Sds {
        Sds::from(data.as_bytes())
    }

    #[test]
    fn test_engine_set_and_get() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k = key("kin");
        let v = Value::Str(Sds::from_str("dzadza"));

        engine.set(&k, v.clone()).unwrap();

        let got = engine.get(&k).unwrap();

        assert_eq!(got, Some(v));
    }

    #[test]
    fn test_engine_get_nonexistent_key() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k = key("not_found");
        let got = engine.get(&k).unwrap();

        assert_eq!(got, None);
    }

    #[test]
    fn test_engine_delete() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k = key("hello");
        let v = Value::Str(Sds::from_str("world"));

        engine.set(&k, v).unwrap();
        engine.del(&k).unwrap();

        let got = engine.get(&k).unwrap();

        assert_eq!(got, None);
    }

    #[test]
    fn test_engine_delete_nonexistent_key() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k = key("ghost");
        // Removing a missing key must not panic or fail.
        let result = engine.del(&k);

        assert!(result.is_ok());
    }

    #[test]
    fn test_engine_mset() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        // Local variables keep the references valid for the whole function.
        let k1 = key("kin1");
        let k2 = key("kin2");
        let v1 = Value::Str(Sds::from_str("dza1"));
        let v2 = Value::Str(Sds::from_str("dza2"));
        // Build a `Vec<(&Sds, Value)>`.
        let entries = vec![(&k1, v1.clone()), (&k2, v2.clone())];

        engine.mset(entries).unwrap();

        // Verify the expected state.
        assert_eq!(engine.get(&k1).unwrap(), Some(v1));
        assert_eq!(engine.get(&k2).unwrap(), Some(v2));
    }

    #[test]
    fn test_engine_mget() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k1 = key("kin1");
        let k2 = key("kin2");
        let v1 = Value::Str(Sds::from_str("dza1"));
        let v2 = Value::Str(Sds::from_str("dza2"));

        engine.set(&k1, v1.clone()).unwrap();
        engine.set(&k2, v2.clone()).unwrap();

        let got = engine.mget(&[&k1, &k2]).unwrap();

        assert_eq!(got, vec![Some(v1), Some(v2)]);
    }

    #[test]
    fn test_engine_rename() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k1 = key("old_key");
        let k2 = key("new_key");
        let v = Value::Str(Sds::from_str("value"));

        engine.set(&k1, v.clone()).unwrap();
        engine.rename(&k1, &k2).unwrap();

        let got = engine.get(&k2).unwrap();

        assert_eq!(got, Some(v));
    }

    #[test]
    fn test_engine_rename_nonexistent_key() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k1 = key("old_key");
        let k2 = key("new_key");
        // Renaming a missing key must return an error.
        let result = engine.rename(&k1, &k2);

        assert!(result.is_err());
    }

    #[test]
    fn test_engine_renamenx() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let k1 = key("old_key");
        let k2 = key("new_key");
        let v = Value::Str(Sds::from_str("value"));

        engine.set(&k1, v.clone()).unwrap();

        let result = engine.renamenx(&k1, &k2).unwrap();

        assert!(result);

        // The old key must be gone and the new key present.
        let got = engine.get(&k2).unwrap();

        assert_eq!(got, Some(v));

        // A second rename must fail because the target key now exists.
        let result = engine.renamenx(&k1, &k2).unwrap();

        assert!(!result);
    }

    #[test]
    fn test_engine_flushdb() {
        let engine = StorageEngine::Memory(InMemoryStore::new());

        engine
            .set(&key("a"), Value::Str(Sds::from_str("x")))
            .unwrap();
        engine
            .set(&key("b"), Value::Str(Sds::from_str("y")))
            .unwrap();
        engine.flushdb().unwrap();

        let a = engine.get(&key("a")).unwrap();
        let b = engine.get(&key("b")).unwrap();

        assert_eq!(a, None);
        assert_eq!(b, None);
    }

    #[test]
    fn test_engine_initialize_memory() {
        let config = StorageConfig {
            storage_type: StorageType::Memory,
        };
        let engine = StorageEngine::initialize(&config);

        assert!(matches!(engine, StorageEngine::Memory(_)));
    }

    #[test]
    fn test_engine_get_store() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let store = engine.get_store();

        assert!(store.mget(&[]).is_ok());
    }

    #[test]
    fn test_engine_get_store_mut() {
        let mut engine = StorageEngine::Memory(InMemoryStore::new());
        let store_mut = engine.get_store_mut();

        assert!(store_mut.set(&key("x"), Value::Int(42)).is_ok());

        let got = store_mut.get(&key("x")).unwrap();

        assert_eq!(got, Some(Value::Int(42)));
    }

    #[test]
    fn test_engine_geo_add_and_pos() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let paris_key = key("cities");
        let paris = key("paris");
        // Add coordinates.
        let added = engine.geo_add(&paris_key, 2.3522, 48.8566, &paris).unwrap();

        assert!(added, "first add must return true");

        let added_again = engine.geo_add(&paris_key, 2.3522, 48.8566, &paris).unwrap();

        assert!(
            !added_again,
            "adding the same member twice must return false"
        );

        // Position.
        let pos = engine.geo_pos(&paris_key, &paris).unwrap().unwrap();

        assert!((pos.lon - 2.3522).abs() < 1e-6);
        assert!((pos.lat - 48.8566).abs() < 1e-6);
    }

    #[test]
    fn test_engine_geo_dist() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let cities_key = key("cities");
        let a = key("a"); // effectively Paris
        let b = key("b"); // effectively Berlin

        engine.geo_add(&cities_key, 2.3522, 48.8566, &a).unwrap();
        engine.geo_add(&cities_key, 13.4050, 52.5200, &b).unwrap();

        // Distance in kilometers.
        let d_km = engine.geo_dist(&cities_key, &a, &b, "km").unwrap().unwrap();

        assert!((d_km - 878.0).abs() < 10.0);

        // Distance in meters.
        let d_m = engine.geo_dist(&cities_key, &a, &b, "m").unwrap().unwrap();

        assert!((d_m - 878_000.0).abs() < 20_000.0);
    }

    #[test]
    fn test_engine_geo_radius() {
        let engine = StorageEngine::Memory(InMemoryStore::new());
        let landmarks_key = key("landmarks");

        engine
            .geo_add(&landmarks_key, 0.0, 0.0, &key("center"))
            .unwrap();
        engine
            .geo_add(&landmarks_key, 0.001, 0.001, &key("near"))
            .unwrap();
        engine
            .geo_add(&landmarks_key, 10.0, 10.0, &key("far"))
            .unwrap();

        // Search within a 0.2 km (200 m) radius.
        let res = engine
            .geo_radius(&landmarks_key, 0.0, 0.0, 0.2, "km")
            .unwrap();
        let names: Vec<_> = res.iter().map(|(m, ..)| m.clone()).collect();

        assert!(names.contains(&"center".to_string()));
        assert!(names.contains(&"near".to_string()));
        assert!(!names.contains(&"far".to_string()));
    }
}
