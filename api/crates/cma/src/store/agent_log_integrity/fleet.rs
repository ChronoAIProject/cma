//! Fleet selection and bounded scheduling; durable proof remains the authority.
use super::*;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

pub(in crate::store) mod telemetry;
#[cfg(test)]
mod tests;

mod to_cma_core_store;
pub(in crate::store) use to_cma_core_store::Activation;
use to_cma_core_store::Prepared;

const SUCCESS_COOLDOWN: Duration = Duration::from_secs(30 * 60);
const MAX_CACHED_AGENTS: usize = 1_024;

impl MongoSandboxStore {
    pub(crate) fn with_fleet_log_percentage(mut self, percent: u8) -> Self {
        self.fleet_log_activation = Arc::new(Activation::new(percent));
        self
    }

    pub(in crate::store) fn bounded_log_enabled(&self, id: &AgentId) -> bool {
        self.bounded_admission_agents.contains(id) || self.fleet_log_activation.selected(id)
    }

    /// Call before opening an append transaction or taking a local writer lock.
    /// Any failure leaves the ordinary append/proof path responsible for the
    /// outcome; quarantine is never bypassed and other Agents remain usable.
    pub(in crate::store) async fn prepare_fleet_log(&self, id: &AgentId) {
        self.fleet_log_activation
            .prepare(id, async {
                let mut session = self
                    .client
                    .start_session()
                    .snapshot(true)
                    .await
                    .map_err(|_| ())?;
                let (agent, trusted) = read::read_proven_agent(self, id, &mut session)
                    .await
                    .map_err(|_| ())?
                    .ok_or(())?;
                if agent.status == layer2_core::sandbox::AgentStatus::Deleted {
                    return Err(());
                }
                if trusted {
                    return Ok(Prepared::Reused);
                }
                drop(session);
                preparation::prepare(self, id).await.map_err(|_| ())?;
                Ok(Prepared::Audited)
            })
            .await;
    }
}
