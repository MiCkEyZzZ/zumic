//! Advanced shard rebalancing and migration planning.
//!
//! This module provides the [`AdvancedRebalancer`], which evaluates shard load
//! distribution, plans slot migrations, executes rebalancing operations,
//! and records rebalancing history.
//!
//! Rebalancing can be initiated by several events represented by
//! [`RebalanceTrigger`], including load imbalance, hot-key detection,
//! manual requests, and shard topology changes.
//!
//! The rebalancer uses [`SlotManager`] to inspect shard load, locate slots,
//! and execute migrations. Its behavior is controlled by [`RebalancerConfig`],
//! which defines load thresholds, migration batch limits, and cooldown periods.
//!
//! Each execution produces a [`RebalanceEvent`] containing migration
//! statistics, execution duration, and load distribution snapshots captured
//! before and after the operation.
//!
//! # Limitations
//!
//! - [`AdvancedRebalancer::evaluate_rebalancing_need`] currently performs
//!   cooldown and empty-distribution checks but does not yet detect or return
//!   rebalancing triggers.
//! - Load-based migration planning uses a simplified slot range rather than
//!   analyzing the actual distribution of slots.
//! - [`RebalancerConfig::hot_key_threshold`] and
//!   [`RebalancerConfig::enable_consistent_hashing`] are configuration fields
//!   that are not currently used by the planning implementation.
//! - Migration failures are reported to standard error and are not returned as
//!   structured errors.
//!
//! # Examples
//!
//! ```ignore
//! let config = RebalancerConfig::default();
//! let rebalancer = AdvancedRebalancer::new(slot_manager, config);
//! ```

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use ordered_float::Pow;

use crate::engine::{ShardId, SlotId, SlotManager};

/// Describes the event that initiated a rebalancing operation.
#[derive(Debug, Clone, PartialEq)]
pub enum RebalanceTrigger {
    /// Indicates that shard loads differ beyond the configured threshold
    LoadImbalance {
        /// Load recorded for the most heavily loaded shard
        max_load: f64,

        /// Load recorded for the least heavily loaded shard
        min_load: f64,
    },

    /// Indicates that a key has been identified as receiving unusually high
    /// operation traffic.
    HotKeyDetected {
        /// Key identified as the source of concentrated traffic
        key: String,

        /// Observed operation rate for the key, expressed in operations per
        /// second
        ops_per_sec: u64,
    },

    /// Requests rebalancing explicitly, without requiring an automatically
    /// detected condition
    ManualTrigger,

    /// Indicates that a new shard has been added to the cluster
    ShardAddition,

    /// Indicates that an existing shard has been removed from the cluster
    ShardRemoval,
}

/// Configuration parameters for [`AdvancedRebalancer`].
pub struct RebalancerConfig {
    /// Multiplier used to classify shards as overloaded or underloaded relative
    /// to the average shard load
    pub load_threshold: f64,

    /// Minimum operation rate, in operations per second, used to identify a hot
    /// key
    pub hot_key_threshold: u64,

    /// Maximum number of slot migrations planned during a single rebalancing
    /// operation
    pub migration_batch_size: usize,

    /// Minimum interval that must elapse between rebalancing executions
    /// initiated through the evaluation workflow
    pub cool_down_period: Duration,

    /// Enables consistent hashing for slot redistribution
    pub enable_consistent_hashing: bool,
}

/// Coordinates shard load evaluation, slot migration planning, and rebalancing
/// execution
pub struct AdvancedRebalancer {
    /// Shared manager responsible for shard and slot operations.
    slot_manager: Arc<SlotManager>,

    /// Configuration used to determine migration planning behavior.
    config: RebalancerConfig,

    /// Timestamp of the most recent rebalancing execution.
    last_rebalance: Instant,

    /// In-memory history of rebalancing events.
    rebalance_history: Vec<RebalanceEvent>,
}

/// Records the outcome and load statistics of a rebalancing operation.
#[derive(Debug, Clone)]
pub struct RebalanceEvent {
    /// Instant at which the rebalancing operation started.
    pub timestamp: Instant,

    /// Trigger responsible for initiating the operation.
    pub trigger_reason: RebalanceTrigger,

    /// Number of slot migrations included in the execution plan.
    pub migrations_planned: usize,

    /// Number of slot migrations successfully completed.
    pub migrations_completed: usize,

    /// Total time spent executing the rebalancing operation.
    pub duration: Duration,

    /// Shard load distribution captured before migration execution.
    pub load_before: HashMap<ShardId, f64>,

    /// Shard load distribution captured after migration execution.
    pub load_after: HashMap<ShardId, f64>,
}

impl AdvancedRebalancer {
    /// Creates a new rebalancer with the specified slot manager and
    /// configuration.
    #[must_use]
    pub fn new(
        slot_manager: Arc<SlotManager>,
        config: RebalancerConfig,
    ) -> Self {
        Self {
            slot_manager,
            config,
            last_rebalance: Instant::now(),
            rebalance_history: Vec::new(),
        }
    }

    /// Evaluates whether the current cluster state requires rebalancing.
    #[must_use]
    pub fn evaluate_rebalancing_need(&self) -> Option<RebalanceTrigger> {
        // Check cooldown period
        if self.last_rebalance.elapsed() < self.config.cool_down_period {
            return None;
        }

        let load_distribution = self.slot_manager.get_load_distribution();
        if load_distribution.is_empty() {
            return None;
        }

        None
    }

    /// Builds a slot migration plan for the specified trigger.
    #[must_use]
    pub fn plan_rebalancing(
        &self,
        trigger: &RebalanceTrigger,
    ) -> Vec<(SlotId, ShardId, ShardId)> {
        match trigger {
            RebalanceTrigger::LoadImbalance { .. } | RebalanceTrigger::ManualTrigger => {
                self.plan_load_based_rebalancing()
            }

            RebalanceTrigger::HotKeyDetected { key, .. } => self.plan_hot_key_redistribution(key),

            _ => Vec::new(),
        }
    }

    /// Executes the migration plan associated with the specified trigger.
    ///
    /// # Errors
    ///
    /// - This method currently does not return a `Result`. Individual migration
    ///   failures are logged and do not abort the remaining migration attempts.
    pub fn execute_rebalancing(
        &mut self,
        trigger: RebalanceTrigger,
    ) -> RebalanceEvent {
        let start_time = Instant::now();
        let load_before = self.slot_manager.get_load_distribution();

        let migrations = self.plan_rebalancing(&trigger);
        let mut completed_migrations = 0;

        for (slot, from_shard, to_shard) in &migrations {
            match self
                .slot_manager
                .start_slot_migration(*slot, *from_shard, *to_shard)
            {
                Ok(()) => {
                    if let Err(e) = self.slot_manager.complete_slot_migration(*slot) {
                        eprintln!("Failed to complete migration for slot {slot}: {e}");
                    } else {
                        completed_migrations += 1;
                    }
                }
                Err(e) => {
                    eprintln!("Failed to start migration for slot {slot}: {e}");
                }
            }
        }

        let duration = start_time.elapsed();
        let load_after = self.slot_manager.get_load_distribution();

        let event = RebalanceEvent {
            timestamp: start_time,
            trigger_reason: trigger,
            migrations_planned: migrations.len(),
            migrations_completed: completed_migrations,
            duration,
            load_before,
            load_after,
        };

        self.rebalance_history.push(event.clone());
        self.last_rebalance = Instant::now();

        event
    }

    /// Returns the recorded rebalancing events.
    #[must_use]
    pub fn get_rebalance_history(&self) -> &[RebalanceEvent] {
        &self.rebalance_history
    }

    /// Calculates the average load-balancing improvement across recent events.
    #[must_use]
    pub fn calculate_rebalance_efficiency(&self) -> Option<f64> {
        if self.rebalance_history.is_empty() {
            return None;
        }

        let recent_events: Vec<_> = self.rebalance_history.iter().rev().take(5).collect();

        let mut efficiency_sum = 0.0;
        let mut count = 0;

        for event in recent_events {
            if !event.load_before.is_empty() && !event.load_after.is_empty() {
                let load_variance_before = calculate_load_variance(&event.load_before);
                let load_variance_after = calculate_load_variance(&event.load_after);

                if load_variance_before > 0.0 {
                    let improvement =
                        (load_variance_before - load_variance_after) / load_variance_before;
                    efficiency_sum += improvement;
                    count += 1;
                }
            }
        }

        if count > 0 {
            Some(efficiency_sum / f64::from(count))
        } else {
            None
        }
    }

    /// Plans slot migrations based on shard load distribution.
    fn plan_load_based_rebalancing(&self) -> Vec<(SlotId, ShardId, ShardId)> {
        let load_distribution = self.slot_manager.get_load_distribution();
        let mut migrations = Vec::new();
        // Calculate average load
        let total_load: f64 = load_distribution.values().sum();
        let avg_load = total_load / load_distribution.len() as f64;
        // Identify overloaded and underloaded shards
        let mut overloaded: Vec<(ShardId, f64)> = Vec::new();
        let mut underloaded: Vec<(ShardId, f64)> = Vec::new();

        for (&shard_id, &load) in &load_distribution {
            if load > avg_load * self.config.load_threshold {
                overloaded.push((shard_id, load));
            } else if load < avg_load / self.config.load_threshold {
                underloaded.push((shard_id, load));
            }
        }

        overloaded.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        underloaded.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());

        // Plan migrations from overloaded to underloaded shards
        for (overloaded_shard, _) in overloaded.iter().take(self.config.migration_batch_size / 2) {
            for (underloaded_shard, _) in underloaded.iter().take(2) {
                // Find slots to migrate (simplified - would use actual slot
                // analysis)
                for slot in 0..100 {
                    // Simplified range
                    if self.slot_manager.get_slot_shard(slot) == Some(*overloaded_shard) {
                        migrations.push((slot, *overloaded_shard, *underloaded_shard));

                        if migrations.len() >= self.config.migration_batch_size {
                            break;
                        }
                    }
                }

                if migrations.len() >= self.config.migration_batch_size {
                    break;
                }
            }

            if migrations.len() >= self.config.migration_batch_size {
                break;
            }
        }

        migrations
    }

    /// Plans a migration intended to redistribute a hot key.
    fn plan_hot_key_redistribution(
        &self,
        hot_key: &str,
    ) -> Vec<(SlotId, ShardId, ShardId)> {
        let slot = self.slot_manager.calculate_slot(hot_key);
        let current_shard = self.slot_manager.get_key_shard(hot_key);

        let load_distribution = self.slot_manager.get_load_distribution();

        // Если все шарды имеют одинаковую нагрузку, миграция не нужна
        if load_distribution
            .values()
            .all(|&load| (load - load_distribution[&current_shard]).abs() < f64::EPSILON)
        {
            return Vec::new();
        }

        let target_shard = load_distribution
            .iter()
            .min_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map_or(0, |(&shard_id, _)| shard_id);

        if target_shard == current_shard {
            Vec::new()
        } else {
            vec![(slot, current_shard, target_shard)]
        }
    }
}

impl Default for RebalancerConfig {
    fn default() -> Self {
        Self {
            load_threshold: 1.5,
            hot_key_threshold: 100,
            migration_batch_size: 64,
            cool_down_period: Duration::from_mins(1),
            enable_consistent_hashing: false,
        }
    }
}

/// Calculates the population variance of shard loads.
fn calculate_load_variance(load_distribution: &HashMap<ShardId, f64>) -> f64 {
    if load_distribution.is_empty() {
        return 0.0;
    }

    let loads: Vec<f64> = load_distribution.values().copied().collect();
    let mean = loads.iter().sum::<f64>() / loads.len() as f64;
    let variance = loads.iter().map(|load| (load - mean).pow(2)).sum::<f64>() / loads.len() as f64;

    variance
}

////////////////////////////////////////////////////////////////////////////////
// Tests
////////////////////////////////////////////////////////////////////////////////

#[cfg(test)]
mod tests {
    use std::{sync::Arc, thread::sleep};

    use super::*;

    fn setup_slot_manager(shard_count: usize) -> Arc<SlotManager> {
        Arc::new(SlotManager::new(shard_count))
    }

    #[test]
    fn test_rebalance_no_load() {
        let slot_manager = setup_slot_manager(4);
        let rebalancer =
            AdvancedRebalancer::new(Arc::clone(&slot_manager), RebalancerConfig::default());

        // Нет нагрузки - ребаланс не нужен
        assert_eq!(rebalancer.evaluate_rebalancing_need(), None);
        assert_eq!(
            rebalancer.plan_rebalancing(&RebalanceTrigger::ManualTrigger),
            [] as [(u16, usize, usize); 0]
        );
    }

    #[test]
    fn test_rebalance_with_overloaded_shard() {
        let slot_manager = setup_slot_manager(4);

        // Симулируем перегрузку первого шарда
        for _ in 0..200 {
            slot_manager.record_operation("key1");
        }

        for _ in 0..50 {
            slot_manager.record_operation("key2");
        }

        // Ждём немного, чтобы cooldown не блокировался
        sleep(Duration::from_millis(10));

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.2,
                hot_key_threshold: 50,
                migration_batch_size: 10,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        let trigger = RebalanceTrigger::ManualTrigger;
        let event = rebalancer.execute_rebalancing(trigger.clone());

        // Проверяем, что миграции были спланированы
        assert!(event.migrations_planned > 0);
        assert_eq!(event.migrations_planned, event.migrations_completed);

        // После rebalance нагрузка должна немного перераспределиться
        let load_after = slot_manager.get_load_distribution();

        assert_ne!(load_after.len(), 0);
    }

    #[test]
    fn test_hot_key_trigger_rebalance() {
        let slot_manager = setup_slot_manager(4);

        // Симулируем один горячий ключ
        for _ in 0..150 {
            slot_manager.record_operation("hot_key");
        }

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.5,
                hot_key_threshold: 100,
                migration_batch_size: 10,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        let trigger = RebalanceTrigger::HotKeyDetected {
            key: "hot_key".to_string(),
            ops_per_sec: 150,
        };
        let event = rebalancer.execute_rebalancing(trigger.clone());

        // Должна быть хотя бы одна миграция для горячего ключа
        assert!(event.migrations_planned > 0);
        assert_eq!(event.migrations_planned, event.migrations_completed);
    }

    #[test]
    fn test_cooldown_prevents_rebalance() {
        let slot_manager = setup_slot_manager(4);
        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.2,
                hot_key_threshold: 50,
                migration_batch_size: 5,
                cool_down_period: Duration::from_secs(5),
                enable_consistent_hashing: false,
            },
        );

        // Запускаем rebalance первый раз
        let trigger = RebalanceTrigger::ManualTrigger;

        rebalancer.execute_rebalancing(trigger.clone());

        // Попытка второго rebalance должна быть заблокирована cooldown
        assert_eq!(rebalancer.evaluate_rebalancing_need(), None);
    }

    #[test]
    fn test_load_imbalance_trigger() {
        let slot_manager = setup_slot_manager(4);

        for _ in 0..200 {
            slot_manager.record_operation("key1");
        }

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.2,
                hot_key_threshold: 50,
                migration_batch_size: 10,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        let trigger = RebalanceTrigger::LoadImbalance {
            max_load: 200.0,
            min_load: 0.0,
        };
        let event = rebalancer.execute_rebalancing(trigger.clone());

        assert!(event.migrations_planned > 0);
        assert_eq!(event.migrations_planned, event.migrations_completed);
    }

    #[test]
    fn test_empty_load_distribution_returns_none() {
        let slot_manager = setup_slot_manager(4);
        let rebalancer =
            AdvancedRebalancer::new(Arc::clone(&slot_manager), RebalancerConfig::default());

        assert_eq!(rebalancer.evaluate_rebalancing_need(), None);
    }

    #[test]
    fn test_migration_batch_limit() {
        let slot_manager = setup_slot_manager(4);

        for i in 0..500 {
            slot_manager.record_operation(&format!("key{i}"));
        }

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.1,
                hot_key_threshold: 50,
                migration_batch_size: 5,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        let trigger = RebalanceTrigger::ManualTrigger;
        let event = rebalancer.execute_rebalancing(trigger);

        assert!(event.migrations_planned <= 5);
    }

    #[test]
    fn test_uniform_load_no_migration() {
        let slot_manager = setup_slot_manager(4);

        for shard_id in 0..4 {
            for _ in 0..50 {
                slot_manager.record_operation(&format!("key{shard_id}"));
            }
        }

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 2.0,
                hot_key_threshold: 50,
                migration_batch_size: 10,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        let trigger = RebalanceTrigger::ManualTrigger;
        let event = rebalancer.execute_rebalancing(trigger);

        assert_eq!(event.migrations_planned, 0);
    }

    #[test]
    fn test_hot_key_already_on_least_loaded_shard() {
        let slot_manager = setup_slot_manager(4);

        let mut rebalancer = AdvancedRebalancer::new(
            Arc::clone(&slot_manager),
            RebalancerConfig {
                load_threshold: 1.5,
                hot_key_threshold: 50,
                migration_batch_size: 10,
                cool_down_period: Duration::from_secs(0),
                enable_consistent_hashing: false,
            },
        );

        // Симулируем равномерную нагрузку
        for shard_id in 0..4 {
            for _ in 0..50 {
                slot_manager.record_operation(&format!("key{shard_id}"));
            }
        }

        let trigger = RebalanceTrigger::HotKeyDetected {
            key: "key0".to_string(),
            ops_per_sec: 60,
        };
        let event = rebalancer.execute_rebalancing(trigger);

        assert_eq!(event.migrations_planned, 0);
    }

    #[test]
    fn test_shard_addition_removal_triggers_no_migration() {
        let slot_manager = setup_slot_manager(4);
        let mut rebalancer =
            AdvancedRebalancer::new(Arc::clone(&slot_manager), RebalancerConfig::default());
        let add_event = rebalancer.execute_rebalancing(RebalanceTrigger::ShardAddition);

        assert_eq!(add_event.migrations_planned, 0);

        let remove_event = rebalancer.execute_rebalancing(RebalanceTrigger::ShardRemoval);

        assert_eq!(remove_event.migrations_planned, 0);
    }
}
