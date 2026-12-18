//! Cluster-level storage spanning multiple shards.
//!
//! Provides [`InClusterStore`], a distributed key-value store that routes keys
//! to [`Storage`] shards via a [`SlotManager`], with background rebalancing and
//! operation metrics.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    thread,
    time::{Duration, Instant},
};

use crate::{
    engine::slot_manager::{ShardId, SlotManager},
    GeoPoint, Sds, Storage, StoreError, StoreResult, Value,
};

/// Distributed key-value store combining multiple shards (`Storage`) under a
/// [`SlotManager`].
pub struct InClusterStore {
    /// List of all shards (each implements `Storage`).
    shards: Vec<Arc<dyn Storage>>,

    /// Key-to-shard distribution manager.
    slot_manager: Arc<SlotManager>,

    /// Handle of the background rebalancer thread.
    rebalancer_handle: Option<thread::JoinHandle<()>>,

    /// Shutdown flag of the background rebalancer.
    shutdown_flag: Arc<Mutex<bool>>,

    /// Primitive operation metrics for the cluster.
    operation_metrics: Arc<RwLock<OperationMetrics>>,
}

/// Operation metrics for the cluster.
///
/// Used by tests and basic monitoring.
#[derive(Debug, Clone)]
pub struct OperationMetrics {
    /// Total number of operations (set/get/del/...).
    pub total_operations: u64,

    /// Number of operations that affected more than one shard.
    pub cross_shard_operations: u64,

    /// Number of slot migrations.
    pub migration_operations: u64,

    /// Number of failed operations (routing errors, etc.).
    pub failed_operations: u64,

    /// Average response time (ms). Computed in a simplified manner for now.
    pub average_response_time_ms: f64,

    /// Time of the last metrics reset.
    pub last_reset: Instant,
}

impl InClusterStore {
    /// Creates a distributed store with the given shards.
    #[must_use]
    pub fn new(shards: Vec<Arc<dyn Storage>>) -> Self {
        let shard_count = shards.len();
        let slot_manager = Arc::new(SlotManager::new(shard_count));
        let shutdown_flag = Arc::new(Mutex::new(false));

        let rebalancer_handle = Self::start_rebalancer(slot_manager.clone(), shutdown_flag.clone());

        Self {
            shards,
            slot_manager,
            rebalancer_handle: Some(rebalancer_handle),
            shutdown_flag,
            operation_metrics: Arc::new(RwLock::new(OperationMetrics {
                last_reset: Instant::now(),
                ..Default::default()
            })),
        }
    }

    /// Creates a distributed store with custom slot-manager wiring.
    #[must_use]
    pub fn new_with_slot_manager(
        shards: Vec<Arc<dyn Storage>>,
        slot_manager: Arc<SlotManager>,
    ) -> Self {
        let shutdown_flag = Arc::new(Mutex::new(false));
        let rebalancer_handle = Self::start_rebalancer(slot_manager.clone(), shutdown_flag.clone());

        Self {
            shards,
            slot_manager,
            rebalancer_handle: Some(rebalancer_handle),
            shutdown_flag,
            operation_metrics: Arc::new(RwLock::new(OperationMetrics {
                last_reset: Instant::now(),
                ..Default::default()
            })),
        }
    }

    /// Starts the background rebalancing thread.
    fn start_rebalancer(
        slot_manager: Arc<SlotManager>,
        shutdown_flag: Arc<Mutex<bool>>,
    ) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let mut last_check = Instant::now();
            let check_interval = Duration::from_secs(10);

            loop {
                // shutdown?
                {
                    let shutdown = *shutdown_flag.lock().unwrap();
                    if shutdown {
                        break;
                    }
                }

                if last_check.elapsed() >= check_interval {
                    if slot_manager.should_rebalance() {
                        let migrations = slot_manager.trigger_rebalance();

                        for (slot, from_shard, to_shard) in migrations {
                            if let Err(e) =
                                slot_manager.start_slot_migration(slot, from_shard, to_shard)
                            {
                                eprintln!("Failed to start migration for slot {slot}: {e:?}");
                            } else {
                                println!(
                                    "Started migration: slot {slot} from shard {from_shard} to shard {to_shard}"
                                );
                            }
                        }
                    }
                    last_check = Instant::now();
                }

                thread::sleep(Duration::from_millis(100));
            }
        })
    }

    /// Returns the shard for the given shard id, or a routing error.
    fn shard_by_id(
        &self,
        shard_id: ShardId,
    ) -> Result<Arc<dyn Storage>, StoreError> {
        if let Some(shard) = self.shards.get(shard_id).cloned() {
            Ok(shard)
        } else {
            self.record_failed_operation();

            Err(StoreError::WrongShard)
        }
    }

    /// Converts an `Sds` key into a borrowed string.
    fn sds_to_str(s: &Sds) -> std::borrow::Cow<'_, str> {
        std::string::String::from_utf8_lossy(s.as_bytes())
    }

    /// Records a successful operation for the given key.
    fn record_operation(
        &self,
        key: &Sds,
    ) {
        let ks = Self::sds_to_str(key);
        self.slot_manager.record_operation(ks.as_ref());
        let mut m = self.operation_metrics.write().unwrap();
        m.total_operations += 1;
    }

    /// Records a cross-shard operation in the metrics.
    fn record_cross_shard_operation(&self) {
        let mut m = self.operation_metrics.write().unwrap();
        m.cross_shard_operations += 1;
    }

    /// Records a failed operation in the metrics.
    fn record_failed_operation(&self) {
        let mut m = self.operation_metrics.write().unwrap();
        m.failed_operations += 1;
    }

    /// Returns the cluster-wide slot manager.
    #[must_use]
    pub const fn get_slot_manager(&self) -> &Arc<SlotManager> {
        &self.slot_manager
    }
}

impl Storage for InClusterStore {
    /// Sets a key-value pair in the cluster store via the target shard.
    fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()> {
        self.record_operation(key);
        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.set(key, value)
    }

    /// Gets a value from the cluster store via the target shard.
    fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>> {
        self.record_operation(key);
        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.get(key)
    }

    /// Deletes a key via the target shard.
    fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool> {
        self.record_operation(key);
        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.del(key)
    }

    /// Increments a key via the target shard.
    fn incr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        self.record_operation(key);
        let shard_id = self
            .slot_manager
            .get_key_shard(Self::sds_to_str(key).as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.incr(key)
    }

    /// Increments a key by a delta via the target shard.
    fn incrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        self.record_operation(key);
        let shard_id = self
            .slot_manager
            .get_key_shard(Self::sds_to_str(key).as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.incrby(key, delta)
    }

    /// Decrements a key via the target shard.
    fn decr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        self.record_operation(key);
        let shard_id = self
            .slot_manager
            .get_key_shard(Self::sds_to_str(key).as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.decr(key)
    }

    /// Decrements a key by a delta via the target shard.
    fn decrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        self.record_operation(key);
        let shard_id = self
            .slot_manager
            .get_key_shard(Self::sds_to_str(key).as_ref());
        let shard = self.shard_by_id(shard_id)?;
        shard.decrby(key, delta)
    }

    /// Sets multiple key-value entries via their target shards.
    fn mset(
        &self,
        entries: Vec<(&Sds, Value)>,
    ) -> StoreResult<()> {
        if entries.is_empty() {
            return Ok(());
        }

        let mut groups: HashMap<ShardId, Vec<(&Sds, Value)>> = HashMap::new();
        for (k, v) in entries {
            let ks = Self::sds_to_str(k);
            let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
            groups.entry(shard_id).or_default().push((k, v));
            self.slot_manager.record_operation(ks.as_ref());
        }

        let groups_count = groups.len();

        for (shard_id, vec) in groups {
            let shard = self.shard_by_id(shard_id)?;
            shard.mset(vec)?;
        }

        if groups_count > 1 {
            self.record_cross_shard_operation();
            // Временно для проверки работы
            let metrics = self.operation_metrics.read().unwrap();
            println!(
                "Cross-shard operations after MSET: {}",
                metrics.cross_shard_operations
            );
        }

        Ok(())
    }

    /// Gets multiple values via the target shards.
    fn mget(
        &self,
        keys: &[&Sds],
    ) -> StoreResult<Vec<Option<Value>>> {
        if keys.is_empty() {
            return Ok(vec![]);
        }

        let mut groups: HashMap<ShardId, Vec<(usize, &Sds)>> = HashMap::new();
        for (i, &k) in keys.iter().enumerate() {
            let ks = Self::sds_to_str(k);
            let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
            groups.entry(shard_id).or_default().push((i, k));
            self.slot_manager.record_operation(ks.as_ref());
        }

        let mut results: Vec<Option<Value>> = vec![None; keys.len()];

        for (shard_id, list) in &groups {
            let shard = self.shard_by_id(*shard_id)?;
            let shard_keys: Vec<&Sds> = list.iter().map(|(_, k)| *k).collect();
            let shard_results = shard.mget(&shard_keys)?;

            for ((idx, _), res) in list.iter().zip(shard_results) {
                results[*idx] = res;
            }
        }

        if groups.len() > 1 {
            self.record_cross_shard_operation();
            // Временно для проверки работы
            let metrics = self.operation_metrics.read().unwrap();
            println!(
                "Cross-shard operations after MGET: {}",
                metrics.cross_shard_operations
            );
        }

        Ok(results)
    }

    /// Renames a key within the target shard.
    fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()> {
        let from_str = Self::sds_to_str(from);
        let to_str = Self::sds_to_str(to);

        let from_shard = self.slot_manager.get_key_shard(from_str.as_ref());
        let to_shard = self.slot_manager.get_key_shard(to_str.as_ref());

        self.slot_manager.record_operation(from_str.as_ref());
        self.slot_manager.record_operation(to_str.as_ref());

        if from_shard != to_shard {
            return Err(StoreError::WrongShard);
        }

        let shard = self.shard_by_id(from_shard)?;
        shard.rename(from, to)
    }

    /// Renames key `from` to `to` if it exists (rename plus check).
    fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool> {
        let from_str = Self::sds_to_str(from);
        let to_str = Self::sds_to_str(to);

        let from_shard = self.slot_manager.get_key_shard(from_str.as_ref());
        let to_shard = self.slot_manager.get_key_shard(to_str.as_ref());

        self.slot_manager.record_operation(from_str.as_ref());
        self.slot_manager.record_operation(to_str.as_ref());

        if from_shard != to_shard {
            return Err(StoreError::WrongShard);
        }

        let shard = self.shard_by_id(from_shard)?;
        shard.renamenx(from, to)
    }

    /// Flushes the cluster databases via all shards.
    fn flushdb(&self) -> StoreResult<()> {
        for shard in &self.shards {
            shard.flushdb()?;
        }
        self.slot_manager.reset_metrics();
        Ok(())
    }

    /// Adds a geo member with coordinates to the target shard.
    fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool> {
        self.record_operation(key);

        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.geo_add(key, lon, lat, member)
    }

    /// Computes the distance between two geo members.
    fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>> {
        self.record_operation(key);

        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.geo_dist(key, member1, member2, unit)
    }

    /// Returns the position of a geo member, if present.
    fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>> {
        self.record_operation(key);

        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.geo_pos(key, member)
    }

    /// Returns geo members within a radius.
    fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        self.record_operation(key);

        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.geo_radius(key, lon, lat, radius, unit)
    }

    /// Returns geo members within a radius of another member.
    fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        self.record_operation(key);

        let key_str = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(key_str.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.geo_radius_by_member(key, member, radius, unit)
    }

    /// Adds members to a geo set; returns the added count.
    fn sadd(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.sadd(key, members)
    }

    /// Returns all members of a geo set.
    fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.smembers(key)
    }

    /// Returns the cardinality of a geo set.
    fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.scard(key)
    }

    /// Checks whether a geo member is in the set.
    fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.sismember(key, member)
    }

    /// Removes members from a geo set; returns the removed count.
    fn srem(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.srem(key, members)
    }

    /// Returns a random member from a geo set.
    fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.srandmember(key, count)
    }

    /// Pops a random member from a geo set.
    fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        self.record_operation(key);

        let ks = Self::sds_to_str(key);
        let shard_id = self.slot_manager.get_key_shard(ks.as_ref());
        let shard = self.shard_by_id(shard_id)?;

        shard.spop(key, count)
    }

    /// Returns the total number of keys across all shards.
    fn dbsize(&self) -> StoreResult<usize> {
        let mut total: usize = 0;

        for shard in &self.shards {
            match shard.dbsize() {
                Ok(n) => total = total.saturating_add(n),
                Err(e) => {
                    self.record_failed_operation();
                    return Err(e);
                }
            }
        }

        Ok(total)
    }

    /// Returns the total approximate memory used across all shards.
    fn used_memory(&self) -> usize {
        self.shards
            .iter()
            .map(|shard| shard.used_memory())
            .fold(0usize, usize::saturating_add)
    }

    /// Saves all shards to persistence.
    fn save(&self) -> StoreResult<()> {
        let mut any_saved = false;

        for shard in &self.shards {
            match shard.save() {
                Ok(()) => {
                    any_saved = true;
                }
                Err(StoreError::UnsupportedOperation(_)) => {
                    // shard не поддерживает persist — просто пропускаем
                }
                Err(e) => {
                    self.record_failed_operation();
                    return Err(e);
                }
            }
        }

        // Если ни один шар не поддерживал save — можно вернуть
        // UnsupportedOperation
        if !any_saved {
            return Err(StoreError::UnsupportedOperation(
                "No shard supports SAVE".into(),
            ));
        }

        Ok(())
    }
}

impl Drop for InClusterStore {
    fn drop(&mut self) {
        // Signal shutdown to background thread
        {
            let mut shutdown = self.shutdown_flag.lock().unwrap();
            *shutdown = true;
        }

        // Wait for background thread to finish
        if let Some(handle) = self.rebalancer_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Default for OperationMetrics {
    fn default() -> Self {
        Self {
            total_operations: 0,
            cross_shard_operations: 0,
            migration_operations: 0,
            failed_operations: 0,
            average_response_time_ms: 0.0,
            last_reset: Instant::now(),
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{InMemoryStore, Sds, Value};

    #[allow(clippy::arc_with_non_send_sync)]
    fn make_cluster(shards: usize) -> InClusterStore {
        let vec = (0..shards)
            .map(|_| Arc::new(InMemoryStore::new()) as Arc<dyn Storage>)
            .collect();
        InClusterStore::new(vec)
    }

    #[test]
    fn test_set_get_del() {
        let cluster = make_cluster(2);
        let key = Sds::from_str("foo");
        let val = Value::Str(Sds::from_str("bar"));

        cluster.set(&key, val.clone()).unwrap();

        assert_eq!(cluster.get(&key).unwrap(), Some(val.clone()));
        assert!(cluster.del(&key).unwrap());
        assert_eq!(cluster.get(&key).unwrap(), None);
    }

    #[test]
    fn test_mset_mget_cross_shard() {
        let cluster = make_cluster(4);
        let k1 = Sds::from_str("key1");
        let k2 = Sds::from_str("key2");
        let v1 = Value::Str(Sds::from_str("v1"));
        let v2 = Value::Str(Sds::from_str("v2"));

        cluster
            .mset(vec![(&k1, v1.clone()), (&k2, v2.clone())])
            .unwrap();

        let res = cluster.mget(&[&k1, &k2]).unwrap();

        assert_eq!(res, vec![Some(v1), Some(v2)]);

        // Проверяем, что cross_shard учёлся
        let metrics = cluster.operation_metrics.read().unwrap().clone();

        assert!(metrics.cross_shard_operations >= 1);
    }

    #[test]
    fn test_rename_and_renamenx() {
        let cluster = make_cluster(1);
        let k1 = Sds::from_str("a");
        let k2 = Sds::from_str("b");

        cluster.set(&k1, Value::Str(Sds::from_str("v"))).unwrap();
        cluster.rename(&k1, &k2).unwrap();

        assert_eq!(
            cluster.get(&k2).unwrap(),
            Some(Value::Str(Sds::from_str("v")))
        );
        assert_eq!(cluster.get(&k1).unwrap(), None);

        let k3 = Sds::from_str("c");

        cluster.set(&k3, Value::Str(Sds::from_str("c"))).unwrap();

        let res = cluster.renamenx(&k2, &k3);

        assert!(res.is_err() || !res.unwrap());
    }

    #[test]
    fn test_flushdb() {
        let cluster = make_cluster(3);
        let key = Sds::from_str("flushme");

        cluster
            .set(&key, Value::Str(Sds::from_str("data")))
            .unwrap();

        assert_eq!(
            cluster.get(&key).unwrap(),
            Some(Value::Str(Sds::from_str("data")))
        );

        cluster.flushdb().unwrap();

        assert_eq!(cluster.get(&key).unwrap(), None);
    }

    #[test]
    fn test_geo_ops() {
        let cluster = make_cluster(2);
        let key = Sds::from_str("geo");
        let member = Sds::from_str("rome");

        assert!(cluster.geo_add(&key, 12.5, 41.9, &member).unwrap());

        let pos = cluster.geo_pos(&key, &member).unwrap().unwrap();

        assert!((pos.lon - 12.5).abs() < 1e-6);
        assert!((pos.lat - 41.9).abs() < 1e-6);

        let member2 = Sds::from_str("milan");

        cluster.geo_add(&key, 9.19, 45.46, &member2).unwrap();

        let dist = cluster
            .geo_dist(&key, &member, &member2, "km")
            .unwrap()
            .unwrap();

        assert!(dist > 400.0); // реальное расстояние ~ 480км
    }
}
