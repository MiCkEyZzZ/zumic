//! Persistent sharded key-value store backed by AOF and snapshots.
//!
//! Provides [`InPersistentStore`], which persists writes through the
//! [`AofLog`] and can compact or recover via the recovery/compaction managers.

use std::{
    cmp::Ordering as CmpOrdering,
    collections::HashMap,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Mutex},
};

use rand::{seq::IteratorRandom, thread_rng};

use super::{
    aof::{AofOp, SyncPolicy},
    write_stream, AofLog, Storage, StreamReader,
};
use crate::{
    engine::{
        compaction::{
            CompactionConfig, CompactionManager, CompactionMetrics, RecoveryStrategy, SnapshotInfo,
        },
        recovery::{RecoveryManager, RecoveryMetrics},
        AofMetrics, CorruptionPolicy,
    },
    GeoPoint, GeoSet, GlobalShardStats, Sds, ShardMetricsSnapshot, ShardedIndex, ShardingConfig,
    StoreError, StoreResult, Value,
};

/// Configuration for [`InPersistentStore`] with compaction support.
#[derive(Debug, Clone)]
pub struct PersistentStoreConfig {
    /// Sharding configuration.
    pub sharding: ShardingConfig,

    /// Sync policy.
    pub sync_policy: SyncPolicy,

    /// AOF corruption handling policy during replay.
    pub corruption_policy: CorruptionPolicy,

    /// Enable detailed operation logging.
    pub enable_operation_logging: bool,

    /// Compaction and snapshot configuration.
    pub compaction: CompactionConfig,

    /// Recovery strategy.
    pub recovery_strategy: RecoveryStrategy,
}

/// Persistent store with durability through AOF and sharded index.
///
/// Keys and values are distributed across shards, and changes are logged to
/// disk.
pub struct InPersistentStore {
    /// Sharded in-memory index for concurrent access.
    index: ShardedIndex<Vec<u8>>,

    /// AOF journal logging changes (one for all shards).
    aof: Mutex<AofLog>,

    /// Recovery manager.
    recovery_manager: Mutex<RecoveryManager>,

    /// Store configuration.
    #[allow(dead_code)]
    config: PersistentStoreConfig,

    /// Path to the AOF file.
    aof_path: PathBuf,
}

impl InPersistentStore {
    /// Opens the persistent store and replays the AOF into the shards.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the AOF cannot be opened or replayed.
    pub fn new<P: AsRef<Path>>(
        path: P,
        config: PersistentStoreConfig,
    ) -> Result<Self, StoreError> {
        let aof_path = path.as_ref().to_path_buf();
        let aof = AofLog::open(path, config.sync_policy, config.corruption_policy)?;
        let index = ShardedIndex::new(config.sharding.clone());

        // Создаём менеджер восстановления
        let recovery_manager = RecoveryManager::new(
            aof_path.clone(),
            Some(config.compaction.clone()),
            config.recovery_strategy.clone(),
        );

        let store = Self {
            index,
            aof: Mutex::new(aof),
            recovery_manager: Mutex::new(recovery_manager),
            config,
            aof_path,
        };

        // Восстанавливаем состояние из AOF
        store.replay_aof()?;

        Ok(store)
    }

    /// Returns the sharding statistics for the cluster.
    pub fn sharding_info(&self) -> (usize, GlobalShardStats) {
        (self.index.num_shards(), self.index.global_stats())
    }

    /// Returns per-shard metrics snapshots.
    pub fn get_shard_metrics(&self) -> Vec<ShardMetricsSnapshot> {
        self.index.collect_metrics()
    }

    /// Returns the current compaction metrics, if a compaction manager is
    /// running.
    ///
    /// # Panics
    #[must_use]
    pub fn get_compaction_metrics(&self) -> Option<CompactionMetrics> {
        let recovery_guard = self.recovery_manager.lock().unwrap();

        recovery_guard
            .compaction_manager()
            .map(CompactionManager::metrics)
    }

    /// Returns the current recovery metrics.
    ///
    /// # Panics
    pub fn get_recovery_metrics(&self) -> RecoveryMetrics {
        let recovery_guard = self.recovery_manager.lock().unwrap();

        recovery_guard.recovery_metrics()
    }

    /// Triggers an immediate compaction.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the compaction trigger fails.
    ///
    /// # Panics
    pub fn trigger_compaction(&self) -> StoreResult<()> {
        let recovery_guard = self.recovery_manager.lock().unwrap();

        recovery_guard.trigger_compaction()
    }

    /// Creates a snapshot of the current state.
    ///
    /// # Errors
    ///
    /// - Returns a store error if the snapshot cannot be created.
    ///
    /// # Panics
    pub fn create_snapshot(&self) -> StoreResult<SnapshotInfo> {
        let recovery_guard = self.recovery_manager.lock().unwrap();

        recovery_guard.create_snapshot()
    }

    /// # Errors
    ///
    /// # Panics
    pub fn get_latest_snapshot_info(&self) -> StoreResult<Option<SnapshotInfo>> {
        let recovery_guard = self.recovery_manager.lock().unwrap();

        if let Some(cm) = recovery_guard.compaction_manager() {
            cm.find_latest_snapshot()
        } else {
            Ok(None)
        }
    }

    /// Returns the current size of the AOF file in bytes.
    #[must_use]
    pub fn get_aof_size(&self) -> u64 {
        std::fs::metadata(&self.aof_path).map_or(0, |metadata| metadata.len())
    }

    /// # Panics
    pub fn get_aof_metrics(&self) -> AofMetrics {
        let aof_guard = self.aof.lock().unwrap();

        aof_guard.metrics()
    }

    /// # Errors
    ///
    /// # Panics
    pub fn shutdown(&self) -> StoreResult<()> {
        // Synchronize the AOF before shutting down background services.
        {
            let mut aof_guard = self.aof.lock().unwrap();

            aof_guard.sync().map_err(StoreError::Io)?;
        }

        // Останавливаем компактирование
        {
            let mut recovery_guard = self.recovery_manager.lock().unwrap();

            recovery_guard.shutdown()?;
        }

        // Опционально создаём финальный снапшот
        if self.config.compaction.enable_snapshots {
            if let Err(e) = self.create_snapshot() {
                eprintln!("Warning: Failed to create shutdown snapshot: {e:?}");
            }
        }

        Ok(())
    }

    #[allow(dead_code)]
    fn initialize_and_recover(&self) -> StoreResult<()> {
        // Инициализируем менеджер восстановления
        {
            let mut recovery_guard = self.recovery_manager.lock().unwrap();

            recovery_guard.initialize(
                std::sync::Arc::new(self.index.clone()),
                self.config.compaction.clone(),
            )?;

            // Выполняем восстановление
            let recovery_stats = recovery_guard.recover(&self.index)?;

            if self.config.enable_operation_logging {
                println!("Recovery completed: {recovery_stats:?}");
                println!(
                    "Recovery rate: {:.2} keys/sec",
                    recovery_stats.recovery_rate_keys_per_sec()
                );
                println!("Data rate: {:.2} MB/s", recovery_stats.data_rate_mbps());
            }
        }

        Ok(())
    }

    fn replay_aof(&self) -> StoreResult<()> {
        let mut aof_guard = self.aof.lock().unwrap();

        aof_guard.replay(|op, key, val| {
            let shard = self.index.get_shard(&key);

            shard.write(|data| {
                match op {
                    AofOp::Set => {
                        if let Some(value) = val {
                            let was_new = !data.contains_key(&key);

                            data.insert(key, value);

                            // Обновляем метрики только для новых ключей
                            if was_new {
                                if let Some(metrics) = shard.metrics.as_ref() {
                                    metrics.increment_key_count();
                                }
                            }
                        }
                    }
                    AofOp::Del => {
                        if data.remove(&key).is_some() {
                            if let Some(metrics) = shard.metrics.as_ref() {
                                metrics.decrement_key_count();
                            }
                        }
                    }
                }
            });
        })?;

        Ok(())
    }

    fn with_two_shards_write<F, R>(
        &self,
        a: usize,
        b: usize,
        mut f: F,
    ) -> R
    where
        F: FnMut(
            &mut std::collections::HashMap<Vec<u8>, Vec<u8>>,
            &mut std::collections::HashMap<Vec<u8>, Vec<u8>>,
        ) -> R,
    {
        let shards = self.index.all_shards();
        let (first_id, second_id) = if a <= b { (a, b) } else { (b, a) };
        let first = &shards[first_id];
        let second = &shards[second_id];
        // Берём write guard один раз для каждого шарда
        let mut g1 = first.data.write().unwrap();
        let mut g2 = second.data.write().unwrap();

        if a == first_id {
            f(&mut g1, &mut g2)
        } else {
            f(&mut g2, &mut g1)
        }
    }
}

impl Storage for InPersistentStore {
    fn set(
        &self,
        key: &Sds,
        value: Value,
    ) -> StoreResult<()> {
        let key_b = key.as_bytes();
        let val_b = value.to_bytes();

        // Логируем в AOF (синхронно для консистентности)
        {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &val_b)?;
        }

        // Записываем в соответствующий шард
        let shard = self.index.get_shard(key_b);

        shard.write(|data| {
            let was_new = !data.contains_key(key_b);

            data.insert(key_b.to_vec(), val_b);

            if was_new {
                // Берём ссылку на metrics, чтобы не перемещать
                // Option<ShardMetrics>
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.increment_key_count();
                }
            }
        });

        Ok(())
    }

    fn get(
        &self,
        key: &Sds,
    ) -> StoreResult<Option<Value>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| match data.get(key_b) {
            Some(val) => Ok(Some(Value::from_bytes(val)?)),
            None => Ok(None),
        })
    }

    fn del(
        &self,
        key: &Sds,
    ) -> StoreResult<bool> {
        let key_b = key.as_bytes();

        let shard = self.index.get_shard(key_b);
        let existed = shard.write(|data| {
            if data.remove(key_b).is_some() {
                // Берём ссылку на метрики, чтобы не перемещать
                // Option<ShardMetrics>
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.decrement_key_count();
                }

                true
            } else {
                false
            }
        });

        if existed {
            let mut aof = self.aof.lock().unwrap();
            aof.append_del(key_b)?;
        }

        Ok(existed)
    }

    fn incr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        self.incrby(key, 1)
    }

    fn incrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        let (next, val_bytes) = shard.write(|data| {
            let current: i64 = match data.get(key_b) {
                Some(raw) => match Value::from_bytes(raw)? {
                    Value::Int(v) => v,
                    Value::Str(s) => s
                        .as_str()?
                        .parse::<i64>()
                        .map_err(|_| StoreError::InvalidType)?,
                    _ => return Err(StoreError::InvalidType),
                },
                None => 0,
            };

            let next = current.checked_add(delta).ok_or(StoreError::InvalidType)?;
            let val = Value::Int(next);
            let bytes = val.to_bytes();
            let was_new = !data.contains_key(key_b);

            data.insert(key_b.to_vec(), bytes.clone());

            if was_new {
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.increment_key_count();
                }
            }

            Ok((next, bytes))
        })?;

        {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &val_bytes)?;
        }

        Ok(next)
    }

    fn decr(
        &self,
        key: &Sds,
    ) -> StoreResult<i64> {
        self.decrby(key, 1)
    }

    fn decrby(
        &self,
        key: &Sds,
        delta: i64,
    ) -> StoreResult<i64> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        let (next, val_bytes) = shard.write(|data| {
            let current: i64 = match data.get(key_b) {
                Some(raw) => match Value::from_bytes(raw)? {
                    Value::Int(v) => v,
                    Value::Str(s) => s
                        .as_str()?
                        .parse::<i64>()
                        .map_err(|_| StoreError::InvalidType)?,
                    _ => return Err(StoreError::InvalidType),
                },
                None => 0,
            };

            let next = current.checked_sub(delta).ok_or(StoreError::InvalidType)?;
            let val = Value::Int(next);
            let bytes = val.to_bytes();
            let was_new = !data.contains_key(key_b);

            data.insert(key_b.to_vec(), bytes.clone());

            if was_new {
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.increment_key_count();
                }
            }

            Ok((next, bytes))
        })?;

        {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &val_bytes)?;
        }

        Ok(next)
    }

    fn mset(
        &self,
        entries: Vec<(&Sds, Value)>,
    ) -> StoreResult<()> {
        let mut kv_lookup: HashMap<Vec<u8>, Vec<u8>> = HashMap::with_capacity(entries.len());

        for (k, v) in &entries {
            kv_lookup.insert(k.as_bytes().to_vec(), v.to_bytes());
        }

        let keys_bytes: Vec<_> = entries.iter().map(|(k, _)| k.as_bytes()).collect();
        let groups = self.index.group_keys_by_shard(&keys_bytes);

        // WAL: логируем все операции
        {
            let mut aof = self.aof.lock().unwrap();

            for (k, v) in &kv_lookup {
                aof.append_set(k.as_slice(), v)?;
            }
        }

        // применяем изменения по шардам
        for (shard_id, shard_keys) in groups {
            let shard = &self.index.all_shards()[shard_id];

            shard.write(|data| {
                let mut new_keys = 0u64;

                for key_bytes in shard_keys {
                    if let Some(val_b) = kv_lookup.get(key_bytes) {
                        let was_new = !data.contains_key(key_bytes);

                        data.insert(key_bytes.to_vec(), val_b.clone());

                        if was_new {
                            new_keys += 1;
                        }
                    }
                }
                if new_keys > 0 {
                    if let Some(metrics) = shard.metrics.as_ref() {
                        metrics
                            .key_count
                            .fetch_add(new_keys, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }

        Ok(())
    }

    fn mget(
        &self,
        keys: &[&Sds],
    ) -> StoreResult<Vec<Option<Value>>> {
        let mut groups: HashMap<usize, Vec<(usize, &[u8])>> = HashMap::new();

        for (i, k) in keys.iter().enumerate() {
            let kb = k.as_bytes();
            let sid = self.index.shard_for_key(kb);

            groups.entry(sid).or_default().push((i, kb));
        }

        let mut result = vec![None; keys.len()];
        let mut shard_ids: Vec<usize> = groups.keys().copied().collect();

        shard_ids.sort_unstable();

        for sid in shard_ids {
            let items = groups.remove(&sid).unwrap();
            let shard = &self.index.all_shards()[sid];
            let shard_results: Vec<Option<Value>> = shard.read(|data| {
                items
                    .iter()
                    .map(|&(_, key_bytes)| {
                        data.get(key_bytes)
                            .map(|val| Value::from_bytes(val))
                            .transpose()
                    })
                    .collect::<Result<Vec<_>, _>>()
            })?;

            for (j, &(orig_idx, _)) in items.iter().enumerate() {
                result[orig_idx].clone_from(&shard_results[j]);
            }
        }

        Ok(result)
    }

    fn rename(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<()> {
        let from_b = from.as_bytes();
        let to_b = to.as_bytes();
        let from_shard_id = self.index.shard_for_key(from_b);
        let to_shard_id = self.index.shard_for_key(to_b);

        if from_shard_id == to_shard_id {
            let shard = &self.index.all_shards()[from_shard_id];
            let value = shard.write(|data| {
                if let Some(val) = data.remove(from_b) {
                    let to_was_new = !data.contains_key(to_b);
                    data.insert(to_b.to_vec(), val.clone());

                    // Берём ссылку на metrics, чтобы не перемещать
                    // Option<ShardMetrics>
                    if let Some(metrics) = shard.metrics.as_ref() {
                        metrics.decrement_key_count();
                        if to_was_new {
                            metrics.increment_key_count();
                        }
                    }

                    Some(val)
                } else {
                    None
                }
            });

            if let Some(val) = value {
                let mut aof = self.aof.lock().unwrap();

                aof.append_del(from_b)?;
                aof.append_set(to_b, &val)?;

                Ok(())
            } else {
                Err(StoreError::KeyNotFound)
            }
        } else {
            let val_res: StoreResult<Vec<u8>> =
                self.with_two_shards_write(from_shard_id, to_shard_id, |from_map, to_map| {
                    if !from_map.contains_key(from_b) {
                        return Err(StoreError::KeyNotFound);
                    }

                    let val = from_map.remove(from_b).unwrap();
                    let to_was_new = !to_map.contains_key(to_b);

                    to_map.insert(to_b.to_vec(), val.clone());

                    // Здесь тоже берём ссылки на метрики (as_ref), чтобы не
                    // перемещать их
                    if let Some(m) = self.index.all_shards()[from_shard_id].metrics.as_ref() {
                        m.decrement_key_count();
                    }

                    if to_was_new {
                        if let Some(m) = self.index.all_shards()[to_shard_id].metrics.as_ref() {
                            m.increment_key_count();
                        }
                    }

                    Ok(val)
                });

            let value = val_res?;
            let mut aof = self.aof.lock().unwrap();

            aof.append_del(from_b)?;
            aof.append_set(to_b, &value)?;

            Ok(())
        }
    }

    fn renamenx(
        &self,
        from: &Sds,
        to: &Sds,
    ) -> StoreResult<bool> {
        let from_b = from.as_bytes();
        let to_b = to.as_bytes();
        let from_shard_id = self.index.shard_for_key(from_b);
        let to_shard_id = self.index.shard_for_key(to_b);

        if from_shard_id == to_shard_id {
            let shard = &self.index.all_shards()[from_shard_id];
            let result = shard.write(|data| {
                if !data.contains_key(from_b) {
                    return Err(StoreError::KeyNotFound);
                }

                if data.contains_key(to_b) {
                    return Ok(false);
                }

                if let Some(val) = data.remove(from_b) {
                    data.insert(to_b.to_vec(), val.clone());

                    Ok(true)
                } else {
                    Ok(false)
                }
            })?;

            if result {
                let mut aof = self.aof.lock().unwrap();

                aof.append_del(from_b)?;
                aof.append_set(to_b, shard.data.read().unwrap().get(to_b).unwrap())?;
            }

            Ok(result)
        } else {
            let res: StoreResult<bool> =
                self.with_two_shards_write(from_shard_id, to_shard_id, |from_map, to_map| {
                    if !from_map.contains_key(from_b) {
                        return Err(StoreError::KeyNotFound);
                    }

                    if to_map.contains_key(to_b) {
                        return Ok(false);
                    }

                    let val = from_map.remove(from_b).unwrap();
                    let to_was_new = !to_map.contains_key(to_b);

                    to_map.insert(to_b.to_vec(), val.clone());

                    if let Some(ref m) = self.index.all_shards()[from_shard_id].metrics {
                        m.decrement_key_count();
                    }
                    if to_was_new {
                        if let Some(ref m) = self.index.all_shards()[to_shard_id].metrics {
                            m.increment_key_count();
                        }
                    }

                    Ok(true)
                });

            let performed = res?;

            if performed {
                let value = {
                    let shard = &self.index.all_shards()[to_shard_id];

                    shard.read(|data| data.get(to_b).cloned().unwrap())
                };
                let mut aof = self.aof.lock().unwrap();

                aof.append_del(from_b)?;
                aof.append_set(to_b, &value)?;
            }

            Ok(performed)
        }
    }

    /// Очищает всё in-memory содержимое всех шардов.
    fn flushdb(&self) -> StoreResult<()> {
        for shard in self.index.all_shards() {
            shard.write(|data| {
                let old_count = data.len() as u64;

                data.clear();

                // Берём ссылку на metrics, чтобы не перемещать
                // Option<ShardMetrics>
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.key_count.fetch_sub(old_count, Ordering::Relaxed);
                }
            });
        }

        Ok(())
    }

    fn geo_add(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        member: &Sds,
    ) -> StoreResult<bool> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        let result: StoreResult<(Vec<u8>, bool)> = shard.write(|data| {
            // Восстанавливаем существующий GeoSet из байтов, если есть
            let mut gs = if let Some(raw) = data.get(key_b) {
                let mut rdr = StreamReader::new(Cursor::new(raw.as_slice()))
                    .map_err(|e| StoreError::Io(e.into()))?;
                let mut tmp = GeoSet::new();

                while let Some(Ok((m_sds, val))) = rdr.next() {
                    if let Value::Array(arr) = val {
                        if let [Value::Float(lon0), Value::Float(lat0)] = &arr[..] {
                            let m = m_sds.as_str()?;

                            tmp.add(m.to_string(), *lon0, *lat0);
                        }
                    }
                }
                tmp
            } else {
                GeoSet::new()
            };

            // Добавляем/обновляем member
            let existed = gs.get(member.as_str()?).is_some();

            gs.add(member.to_string(), lon, lat);

            let added = !existed;

            // Сериализуем все записи через итератор (gs.iter()), для
            // детерминированности сортируем по имени.
            let mut entries_vec: Vec<(String, Value)> = gs
                .iter()
                .map(|(m, p)| {
                    let v = Value::Array(vec![Value::Float(p.lon), Value::Float(p.lat)]);
                    (m.clone(), v)
                })
                .collect();

            entries_vec.sort_unstable_by(|a, b| a.0.cmp(&b.0));

            let mut buf = Vec::new();
            let entries_iter = entries_vec.into_iter().map(|(m, v)| (Sds::from_str(&m), v));

            write_stream(&mut buf, entries_iter).map_err(|e| StoreError::Io(e.into()))?;

            // Сохраняем в shard
            let was_new_key = !data.contains_key(key_b);

            data.insert(key_b.to_vec(), buf.clone());

            // Обновляем метрики через ссылку, не перемещая Option
            if was_new_key {
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.increment_key_count();
                }
            }

            Ok((buf, added))
        });

        let result = result?;

        // Логируем новое состояние в AOF
        {
            let mut aof = self.aof.lock().unwrap();
            aof.append_set(key_b, &result.0)?;
        }

        Ok(result.1)
    }

    fn geo_dist(
        &self,
        key: &Sds,
        member1: &Sds,
        member2: &Sds,
        unit: &str,
    ) -> StoreResult<Option<f64>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            let Some(raw) = data.get(key_b) else {
                return Ok(None);
            };

            let mut gs = GeoSet::new();
            let mut rdr = StreamReader::new(Cursor::new(raw.as_slice()))
                .map_err(|e| StoreError::Io(e.into()))?;

            while let Some(Ok((m_sds, val))) = rdr.next() {
                if let Value::Array(arr) = val {
                    if let [Value::Float(lon0), Value::Float(lat0)] = &arr[..] {
                        let m = m_sds.as_str()?;

                        gs.add(m.to_string(), *lon0, *lat0);
                    }
                }
            }

            let m1 = member1.as_str()?;
            let m2 = member2.as_str()?;
            let meters = gs.dist(m1, m2);

            Ok(meters.map(|m| match unit {
                "km" => m / 1000.0,
                "mi" => m / 1609.344,
                "ft" => m * 3.28084,
                _ => m,
            }))
        })
    }

    fn geo_pos(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<Option<GeoPoint>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            let Some(raw) = data.get(key_b) else {
                return Ok(None);
            };

            let mut rdr = StreamReader::new(Cursor::new(raw.as_slice()))
                .map_err(|e| StoreError::Io(e.into()))?;

            while let Some(Ok((m_sds, val))) = rdr.next() {
                if m_sds.as_str()? == member.as_str()? {
                    if let Value::Array(arr) = val {
                        if let [Value::Float(lon), Value::Float(lat)] = &arr[..] {
                            return Ok(Some(GeoPoint {
                                lon: *lon,
                                lat: *lat,
                            }));
                        }
                    }
                }
            }
            Ok(None)
        })
    }

    fn geo_radius(
        &self,
        key: &Sds,
        lon: f64,
        lat: f64,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            let Some(raw) = data.get(key_b) else {
                return Ok(Vec::new());
            };

            let mut gs = GeoSet::new();
            let mut rdr = StreamReader::new(Cursor::new(raw.as_slice()))
                .map_err(|e| StoreError::Io(e.into()))?;

            while let Some(Ok((m_sds, val))) = rdr.next() {
                if let Value::Array(arr) = val {
                    if let [Value::Float(lon0), Value::Float(lat0)] = &arr[..] {
                        let m = m_sds.as_str()?;

                        gs.add(m.to_string(), *lon0, *lat0);
                    }
                }
            }

            let r_m = match unit {
                "km" => radius * 1000.0,
                "mi" => radius * 1609.344,
                "ft" => radius / 3.28084,
                _ => radius,
            };

            let mut out = Vec::new();

            for (m, dist_m) in gs.radius(lon, lat, r_m) {
                let dist = match unit {
                    "km" => dist_m / 1000.0,
                    "mi" => dist_m / 1609.344,
                    "ft" => dist_m * 3.28084,
                    _ => dist_m,
                };
                let pt = gs.get(&m).unwrap();

                out.push((m, dist, pt));
            }
            Ok(out)
        })
    }

    fn geo_radius_by_member(
        &self,
        key: &Sds,
        member: &Sds,
        radius: f64,
        unit: &str,
    ) -> StoreResult<Vec<(String, f64, GeoPoint)>> {
        let center = self.geo_pos(key, member)?;

        if let Some(GeoPoint { lon, lat }) = center {
            self.geo_radius(key, lon, lat, radius, unit)
        } else {
            Ok(vec![])
        }
    }

    fn sadd(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);
        // результат и буфер для новой сериализации чтобы залогировать в AOF
        // позже
        let mut added = 0usize;
        let mut new_buf_opt: Option<Vec<u8>> = None;
        let mut was_new_key = false;

        shard.write(|data| -> Result<(), StoreError> {
            if let Some(raw) = data.get(key_b) {
                // существующее значение — парсим
                let mut val = Value::from_bytes(raw)?;

                match &mut val {
                    Value::Set(set) => {
                        for m in members {
                            if set.insert(m.clone()) {
                                added += 1;
                            }
                        }

                        let bytes = val.to_bytes();

                        data.insert(key_b.to_vec(), bytes.clone());
                        new_buf_opt = Some(bytes);
                    }
                    _ => return Err(StoreError::WrongType("SADD: key is not a set".into())),
                }
            } else {
                // создаём новый set
                let mut set = std::collections::HashSet::with_capacity(members.len());

                for m in members {
                    if set.insert(m.clone()) {
                        added += 1;
                    }
                }

                let val = Value::Set(set);
                let bytes = val.to_bytes();

                data.insert(key_b.to_vec(), bytes.clone());

                new_buf_opt = Some(bytes);
                was_new_key = true;
            }

            // обновляем метрики, если появился новый ключ
            if was_new_key {
                if let Some(metrics) = shard.metrics.as_ref() {
                    metrics.increment_key_count();
                }
            }

            Ok(())
        })?;

        // Логируем в AOF только если изменили или создали ключ
        if let Some(buf) = new_buf_opt {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &buf)?;
        }

        Ok(added)
    }

    fn smembers(
        &self,
        key: &Sds,
    ) -> StoreResult<Vec<Sds>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            if let Some(raw) = data.get(key_b) {
                let val = Value::from_bytes(raw)?;

                match val {
                    Value::Set(set) => Ok(set.into_iter().collect()),
                    _ => Err(StoreError::WrongType("SMEMBERS: key is not a set".into())),
                }
            } else {
                Ok(Vec::new())
            }
        })
    }

    fn scard(
        &self,
        key: &Sds,
    ) -> StoreResult<usize> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            if let Some(raw) = data.get(key_b) {
                let val = Value::from_bytes(raw)?;

                match val {
                    Value::Set(set) => Ok(set.len()),
                    _ => Err(StoreError::WrongType("SCARD: key is not a set".into())),
                }
            } else {
                Ok(0)
            }
        })
    }

    fn sismember(
        &self,
        key: &Sds,
        member: &Sds,
    ) -> StoreResult<bool> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            if let Some(raw) = data.get(key_b) {
                let val = Value::from_bytes(raw)?;

                match val {
                    Value::Set(set) => Ok(set.contains(member)),
                    _ => Err(StoreError::WrongType("SISMEMBER: key is not a set".into())),
                }
            } else {
                Ok(false)
            }
        })
    }

    fn srem(
        &self,
        key: &Sds,
        members: &[Sds],
    ) -> StoreResult<usize> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);
        let mut removed = 0usize;
        let mut new_buf_opt: Option<Vec<u8>> = None;
        let mut remove_key = false;

        shard.write(|data| -> Result<(), StoreError> {
            if let Some(raw) = data.get(key_b) {
                let mut val = Value::from_bytes(raw)?;

                match &mut val {
                    Value::Set(set) => {
                        for m in members {
                            if set.remove(m) {
                                removed += 1;
                            }
                        }
                        if set.is_empty() {
                            // пометим на удаление
                            remove_key = true;
                        } else {
                            let bytes = val.to_bytes();

                            data.insert(key_b.to_vec(), bytes.clone());

                            new_buf_opt = Some(bytes);
                        }
                    }
                    _ => return Err(StoreError::WrongType("SREM: key is not a set".into())),
                }
            } else {
                // ключ не существует
                return Ok(());
            }

            Ok(())
        })?;

        // если нужно — удаляем ключ и обновляем метрики
        if remove_key {
            let shard = self.index.get_shard(key_b);

            shard.write(|data| {
                if data.remove(key_b).is_some() {
                    if let Some(metrics) = shard.metrics.as_ref() {
                        metrics.decrement_key_count();
                    }
                }
            });

            let mut aof = self.aof.lock().unwrap();

            aof.append_del(key_b)?;
        } else if let Some(buf) = new_buf_opt {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &buf)?;
        }

        Ok(removed)
    }

    fn srandmember(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);

        shard.read(|data| {
            if let Some(raw) = data.get(key_b) {
                let val = Value::from_bytes(raw)?;

                match val {
                    Value::Set(set) => {
                        let mut rng = thread_rng();

                        match count.cmp(&1) {
                            CmpOrdering::Equal => {
                                Ok(set.iter().cloned().choose(&mut rng).into_iter().collect())
                            }
                            CmpOrdering::Greater => {
                                let cnt = usize::try_from(count).expect("count is positive");

                                Ok(set.into_iter().choose_multiple(&mut rng, cnt))
                            }
                            CmpOrdering::Less => Ok(Vec::new()),
                        }
                    }
                    _ => Err(StoreError::WrongType(
                        "SRANDMEMBER: key is not a set".into(),
                    )),
                }
            } else {
                Ok(Vec::new())
            }
        })
    }

    fn spop(
        &self,
        key: &Sds,
        count: isize,
    ) -> StoreResult<Vec<Sds>> {
        let key_b = key.as_bytes();
        let shard = self.index.get_shard(key_b);
        let mut out = Vec::new();
        let mut new_buf_opt: Option<Vec<u8>> = None;
        let mut remove_key = false;

        shard.write(|data| -> Result<(), StoreError> {
            if let Some(raw) = data.get(key_b) {
                let mut val = Value::from_bytes(raw)?;

                match &mut val {
                    Value::Set(set) => {
                        let mut rng = thread_rng();
                        let cnt = usize::try_from(count).unwrap_or(1);

                        for _ in 0..cnt {
                            if let Some(item) = set.iter().cloned().choose(&mut rng) {
                                set.remove(&item);
                                out.push(item);
                            } else {
                                break;
                            }
                        }

                        if set.is_empty() {
                            remove_key = true;
                        } else {
                            let bytes = val.to_bytes();
                            data.insert(key_b.to_vec(), bytes.clone());
                            new_buf_opt = Some(bytes);
                        }
                    }
                    _ => return Err(StoreError::WrongType("SPOP: key is not a set".into())),
                }
            } else {
                // ключ не существует
                return Ok(());
            }
            Ok(())
        })?;

        if remove_key {
            let shard = self.index.get_shard(key_b);

            shard.write(|data| {
                if data.remove(key_b).is_some() {
                    if let Some(metrics) = shard.metrics.as_ref() {
                        metrics.decrement_key_count();
                    }
                }
            });

            let mut aof = self.aof.lock().unwrap();

            aof.append_del(key_b)?;
        } else if let Some(buf) = new_buf_opt {
            let mut aof = self.aof.lock().unwrap();

            aof.append_set(key_b, &buf)?;
        }

        Ok(out)
    }

    fn dbsize(&self) -> StoreResult<usize> {
        let stats = self.index.global_stats();

        Ok(stats.total_keys as usize)
    }

    fn save(&self) -> StoreResult<()> {
        // 1. Сначала делаем fsync AOF файла
        {
            let mut aof_guard = self.aof.lock().unwrap();

            aof_guard.flush().map_err(StoreError::Io)?;
        }

        // 2. Создаём снапшот, если включено
        if self.config.compaction.enable_snapshots {
            let snapshot_info = self.create_snapshot()?;

            if self.config.enable_operation_logging {
                println!("Snapshot created: {snapshot_info:?}");
            }
        }

        Ok(())
    }
}

impl Default for PersistentStoreConfig {
    fn default() -> Self {
        Self {
            sharding: ShardingConfig::default(),
            sync_policy: SyncPolicy::Always,
            corruption_policy: CorruptionPolicy::Log,
            enable_operation_logging: false,
            compaction: CompactionConfig::default(),
            recovery_strategy: RecoveryStrategy::Auto,
        }
    }
}

impl Drop for InPersistentStore {
    fn drop(&mut self) {
        if let Err(e) = self.shutdown() {
            eprintln!("Error during store shutdown: {e:?}");
        }
    }
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use tempfile::NamedTempFile;

    use super::*;

    // Вспомогательная функция для создания хранилища с sharding
    fn new_sharded_store(num_shards: usize) -> Result<InPersistentStore, StoreError> {
        let temp_file = NamedTempFile::new()?;
        let config = PersistentStoreConfig {
            sharding: ShardingConfig {
                num_shards,
                enable_metrics: true,
                slow_operation_threshold_us: 1000,
            },
            sync_policy: SyncPolicy::Always,
            corruption_policy: CorruptionPolicy::Log,
            enable_operation_logging: false,
            compaction: CompactionConfig::default(),
            recovery_strategy: RecoveryStrategy::Auto,
        };

        InPersistentStore::new(temp_file, config)
    }

    #[test]
    fn test_set_and_get() -> StoreResult<()> {
        let store = new_sharded_store(4)?;
        let key = Sds::from_str("test_key");
        let value = Value::Str(Sds::from_str("test_value"));

        store.set(&key, value.clone())?;

        let retrieved = store.get(&key)?;

        assert_eq!(retrieved, Some(value));

        // Проверяем, что ключ попал в правильный шард
        let stats = store.sharding_info().1;

        assert_eq!(stats.total_keys, 1);

        Ok(())
    }

    #[test]
    fn test_sharded_mset_mget() -> StoreResult<()> {
        let store = new_sharded_store(3)?;

        // --- базовый сценарий: небольшое количество ключей ---
        let keys: Vec<Sds> = (0..10)
            .map(|i| Sds::from_str(&format!("key_{i}")))
            .collect();
        let values: Vec<Value> = (0..10)
            .map(|i| Value::Str(Sds::from_str(&format!("value_{i}"))))
            .collect();

        let entries: Vec<(&Sds, Value)> = keys.iter().zip(values.iter().cloned()).collect();
        store.mset(entries)?;

        let key_refs: Vec<&Sds> = keys.iter().collect();
        let retrieved = store.mget(&key_refs)?;

        assert_eq!(retrieved.len(), 10);

        for (i, result) in retrieved.iter().enumerate() {
            assert_eq!(*result, Some(values[i].clone()));
        }

        let stats = store.sharding_info().1;

        assert_eq!(stats.total_keys, 10);

        // --- проверка балансировки на большом числе ключей ---
        let big_keys: Vec<Sds> = (0..3000)
            .map(|i| Sds::from_str(&format!("big_key_{i}")))
            .collect();
        let big_values: Vec<Value> = (0..3000)
            .map(|i| Value::Str(Sds::from_str(&format!("val_{i}"))))
            .collect();
        let big_entries: Vec<(&Sds, Value)> =
            big_keys.iter().zip(big_values.iter().cloned()).collect();

        store.mset(big_entries)?;

        let stats_big = store.sharding_info().1;

        assert_eq!(stats_big.total_keys, 3010); // 10 старых + 3000 новых
                                                // теперь должно быть нормальное
                                                // распределение
        assert!(
            stats_big.balance_ratio() <= 2.0,
            "shards are too imbalanced: ratio={}",
            stats_big.balance_ratio()
        );

        Ok(())
    }

    #[test]
    fn test_aof_replay_and_cross_shard_rename() -> StoreResult<()> {
        // создаём отдельный temp file, чтобы можно было переоткрыть store и
        // проверить replay
        let temp_file = NamedTempFile::new()?;
        let config = PersistentStoreConfig {
            sharding: ShardingConfig {
                num_shards: 4,
                enable_metrics: true,
                slow_operation_threshold_us: 1000,
            },
            sync_policy: SyncPolicy::Always,
            corruption_policy: CorruptionPolicy::Log,
            enable_operation_logging: false,
            compaction: CompactionConfig::default(),
            recovery_strategy: RecoveryStrategy::Auto,
        };

        // 1) open, write, rename across shards
        let store = InPersistentStore::new(temp_file.path(), config.clone())?;
        // гарантируем разные шарды — пробуем искать пару ключей, которые
        // попадают в разные шарды
        let k1 = Sds::from_str("k_0");
        let mut k2 = Sds::from_str("k_1");

        while store.index.shard_for_key(k1.as_bytes()) == store.index.shard_for_key(k2.as_bytes()) {
            // модифицируем k2, пока не попадут в разные шарды
            let n = rand::random::<u32>() % 10000;
            k2 = Sds::from_str(&format!("k_{n}"));
        }

        let v = Value::Str(Sds::from_str("value"));

        store.set(&k1, v.clone())?;
        // cross-shard rename
        store.rename(&k1, &k2)?;

        assert!(store.get(&k1)?.is_none());
        assert_eq!(store.get(&k2)?, Some(v.clone()));

        // Drop store (закроет aof), открыть новый и проверить replay
        drop(store);

        let reopened = InPersistentStore::new(temp_file.path(), config.clone())?;

        assert_eq!(reopened.get(&k1)?, None);
        assert_eq!(reopened.get(&k2)?, Some(v));

        Ok(())
    }

    #[test]
    fn test_flushdb_clears_all_and_metrics_zeroed() -> StoreResult<()> {
        let store = new_sharded_store(3)?;

        // наполняем базу
        for i in 0..30 {
            let k = Sds::from_str(&format!("flush_key_{i}"));
            let v = Value::Str(Sds::from_str(&format!("val_{i}")));
            store.set(&k, v)?;
        }

        // убедимся, что ключи появились
        let stats_before = store.sharding_info().1;

        assert_eq!(stats_before.total_keys, 30);

        // flush
        store.flushdb()?;

        // все ключи должны быть отсутствовать
        for i in 0..30 {
            let k = Sds::from_str(&format!("flush_key_{i}"));

            assert!(store.get(&k)?.is_none());
        }

        let stats_after = store.sharding_info().1;

        assert_eq!(stats_after.total_keys, 0);

        Ok(())
    }

    #[test]
    fn test_geo_add_pos_and_dist() -> StoreResult<()> {
        let store = new_sharded_store(2)?;
        let key = Sds::from_str("geo_key");
        let m1 = Sds::from_str("m1");
        let m2 = Sds::from_str("m2");

        // добавляем две точки: (0,0) и (0,1) в метрах примерно 111km?
        // (примерно)
        store.geo_add(&key, 0.0, 0.0, &m1)?;
        store.geo_add(&key, 0.0, 1.0, &m2)?;

        // позиции
        let p1 = store.geo_pos(&key, &m1)?;
        let p2 = store.geo_pos(&key, &m2)?;

        assert!(p1.is_some() && p2.is_some());

        // distance (в метрах) — должна быть положительная и не NaN
        let d = store.geo_dist(&key, &m1, &m2, "km")?;

        assert!(d.is_some());

        let d_km = d.unwrap();

        assert!(d_km > 0.0);

        Ok(())
    }

    #[test]
    fn test_save_keeps_everysec_background_flusher_running() -> StoreResult<()> {
        let temp_file = NamedTempFile::new()?;
        let compaction = CompactionConfig {
            enable_snapshots: false,
            ..CompactionConfig::default()
        };
        let config = PersistentStoreConfig {
            sharding: ShardingConfig {
                num_shards: 2,
                enable_metrics: true,
                slow_operation_threshold_us: 1000,
            },
            sync_policy: SyncPolicy::EverySec,
            corruption_policy: CorruptionPolicy::Log,
            enable_operation_logging: false,
            compaction,
            recovery_strategy: RecoveryStrategy::Auto,
        };
        let store = InPersistentStore::new(temp_file.path(), config)?;
        let first_key = Sds::from_str("before_save");
        let first_value = Value::Str(Sds::from_str("first_value"));

        store.set(&first_key, first_value)?;

        // SAVE must flush the AOF without stopping the background worker.
        store.save()?;

        let metrics_after_save = store.get_aof_metrics();

        assert!(metrics_after_save.flush_count > 0);
        assert_eq!(metrics_after_save.flush_errors, 0);

        let second_key = Sds::from_str("after_save");
        let second_value = Value::Str(Sds::from_str("second_value"));

        store.set(&second_key, second_value)?;

        // Wait for the background worker to synchronize the new record.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);

        while store.get_aof_metrics().flush_count <= metrics_after_save.flush_count
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }

        let final_metrics = store.get_aof_metrics();

        assert!(
            final_metrics.flush_count > metrics_after_save.flush_count,
            "background flusher stopped after SAVE"
        );
        assert_eq!(final_metrics.flush_errors, 0);

        Ok(())
    }
}
