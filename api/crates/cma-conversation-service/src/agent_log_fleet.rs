//! Fleet selection and bounded scheduling; durable proof remains the authority.
pub use crate::agent_log_fleet_policy::FleetPrepared as Prepared;
use crate::agent_log_fleet_policy::{
    fleet_bucket_selected, fleet_in_cooldown, fleet_insertion_evicts, fleet_percentage,
    fleet_preparation, FleetPercentage, FleetPreparation,
};
use cma_types::AgentId;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

#[cfg(test)]
use std::sync::Arc;

#[cfg(test)]
#[path = "agent_log_fleet_tests.rs"]
mod tests;

#[derive(Clone, Copy)]
pub enum FleetEvent {
    Busy,
    Reused,
    Prepared,
    Failed,
}

const PREPARATION_DEADLINE: Duration = Duration::from_secs(10);
const FAILURE_COOLDOWN: Duration = Duration::from_secs(60);
const SUCCESS_COOLDOWN: Duration = Duration::from_secs(30 * 60);
const MAX_CACHED_AGENTS: usize = 1_024;

pub struct Activation {
    percent: u8,
    slots: Semaphore,
    record: fn(FleetEvent),
    cooldowns: Mutex<BTreeMap<AgentId, Instant>>,
}

impl Default for Activation {
    // formal: no decision — Use the documented default disabled fleet percentage.
    fn default() -> Self {
        Self::new(0)
    }
}

impl Activation {
    // formal: core — Use the validated percentage and the original single slot. | agent_log_fleet_policy::fleet_percentage
    pub fn new(percent: u8) -> Self {
        Self::with_recorder(percent, |_| {})
    }

    // formal: core — Take only a validated rollout percentage and retain its event sink. | agent_log_fleet_policy::fleet_percentage
    pub fn with_recorder(percent: u8, record: fn(FleetEvent)) -> Self {
        assert!(
            !matches!(fleet_percentage(percent), FleetPercentage::Invalid),
            "fleet percentage must be validated by config"
        );
        Self {
            percent,
            slots: Semaphore::new(1),
            record,
            cooldowns: Mutex::new(BTreeMap::new()),
        }
    }

    // formal: core — Apply the percentage to the unchanged digest prefix. | agent_log_fleet_policy::fleet_bucket_selected
    pub fn selected(&self, id: &AgentId) -> bool {
        if matches!(fleet_percentage(self.percent), FleetPercentage::Disabled) {
            return false;
        }
        let mut digest = Sha256::new();
        digest.update(b"cma.agent-log.fleet.v1\0");
        digest.update(id.as_str().as_bytes());
        let hash = digest.finalize();
        let prefix = u64::from_be_bytes(hash[..8].try_into().expect("SHA-256 prefix"));
        fleet_bucket_selected(prefix, self.percent)
    }

    // formal: core — Use the original two cooldown observations, one permit and bounded preparation outcome. | agent_log_fleet_policy::fleet_preparation
    pub async fn prepare<F>(&self, id: &AgentId, operation: F)
    where
        F: std::future::Future<Output = Result<Prepared, ()>>,
    {
        if !self.selected(id) {
            return;
        }
        let now = Instant::now();
        // Cache only scheduling. Neither a positive nor a negative entry grants
        // trust: the caller still validates the fresh durable snapshot.
        if self
            .cooldowns
            .lock()
            .expect("fleet scheduling poisoned")
            .get(id)
            .is_some_and(|until| {
                fleet_in_cooldown(
                    until
                        .checked_duration_since(now)
                        .map(|time| time.as_nanos()),
                )
            })
        {
            return;
        }
        let Ok(_permit) = self.slots.try_acquire() else {
            (self.record)(FleetEvent::Busy);
            return;
        };
        if self
            .cooldowns
            .lock()
            .expect("fleet scheduling poisoned")
            .get(id)
            .is_some_and(|until| {
                fleet_in_cooldown(
                    until
                        .checked_duration_since(Instant::now())
                        .map(|time| time.as_nanos()),
                )
            })
        {
            return;
        }
        self.remember(id, now + FAILURE_COOLDOWN);
        let outcome = tokio::time::timeout(PREPARATION_DEADLINE, operation).await;
        match fleet_preparation(outcome) {
            FleetPreparation::Success(prepared) => {
                self.remember(id, Instant::now() + SUCCESS_COOLDOWN);
                (self.record)(match prepared {
                    Prepared::Reused => FleetEvent::Reused,
                    Prepared::Audited => FleetEvent::Prepared,
                });
            }
            FleetPreparation::Failed => (self.record)(FleetEvent::Failed),
        }
        // Cancellation drops the semaphore permit and leaves only this Agent's
        // short cooldown. No background task outlives the requesting future.
    }

    // formal: core — Keep the original eviction decision and stable earliest retained deadline. | agent_log_fleet_policy::fleet_insertion_evicts
    fn remember(&self, id: &AgentId, until: Instant) {
        let mut cache = self.cooldowns.lock().expect("fleet scheduling poisoned");
        if fleet_insertion_evicts(cache.contains_key(id), cache.len(), MAX_CACHED_AGENTS) {
            let oldest = cache
                .iter()
                .min_by_key(|(_, expiry)| *expiry)
                .map(|(id, _)| id.clone())
                .expect("nonempty bounded cache");
            cache.remove(&oldest);
        }
        cache.insert(id.clone(), until);
    }
}
