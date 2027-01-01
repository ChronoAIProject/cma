use super::{preparation, read, AgentId, MongoSandboxStore};
use std::sync::Arc;
use cma_conversation_service::{
    agent_log_fleet::{FleetEvent, Prepared},
    agent_log_fleet_policy::{fleet_log_enabled, fleet_snapshot, FleetSnapshot},
};

pub(in crate::store) use cma_conversation_service::agent_log_fleet::Activation;

#[path = "fleet/telemetry.rs"]
pub(in crate::store) mod telemetry;

fn record(event: FleetEvent) {
    telemetry::record(match event {
        FleetEvent::Busy => telemetry::Event::Busy,
        FleetEvent::Reused => telemetry::Event::Reused,
        FleetEvent::Prepared => telemetry::Event::Prepared,
        FleetEvent::Failed => telemetry::Event::Failed,
    });
}

impl MongoSandboxStore {
    pub(crate) fn with_fleet_log_percentage(mut self, percent: u8) -> Self {
        self.fleet_log_activation = Arc::new(Activation::with_recorder(percent, record));
        self
    }

    pub(in crate::store) fn bounded_log_enabled(&self, id: &AgentId) -> bool {
        fleet_log_enabled(self.bounded_admission_agents.contains(id), || {
            self.fleet_log_activation.selected(id)
        })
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
                let observed = read::read_proven_agent(self, id, &mut session)
                    .await
                    .map_err(|_| ())?;
                match fleet_snapshot(observed.as_ref().map(|(agent, trusted)| (agent.status, *trusted))) {
                    FleetSnapshot::Missing | FleetSnapshot::Deleted => return Err(()),
                    FleetSnapshot::Trusted => return Ok(Prepared::Reused),
                    FleetSnapshot::NeedsPreparation => {}
                }
                drop(session);
                preparation::prepare(self, id).await.map_err(|_| ())?;
                Ok(Prepared::Audited)
            })
            .await;
    }
}
