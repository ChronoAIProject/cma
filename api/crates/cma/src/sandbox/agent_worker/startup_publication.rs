//! Bind first Ready telemetry to the worker's registry and bounded lookup.

use cma_sandbox_ops::agent_worker::startup_publication;
use layer2_core::sandbox::store::AgentStartupClaim;

use super::AgentWorker;

impl AgentWorker {
    // formal: core — Bind the original Agent, Sandbox, clock and worker callbacks. | cma_sandbox_ops::agent_worker::startup_publication::startup_ready_committed
    pub(in crate::sandbox::agent_worker) fn startup_ready_committed(
        &self,
        claim: &AgentStartupClaim,
        publication_started: tokio::time::Instant,
    ) {
        startup_publication::startup_ready_committed(
            &claim.agent,
            &claim.sandbox,
            publication_started,
            |agent| self.take_startup_timing(agent),
            |agent, ready, runtime, timing| {
                self.schedule_completion_event(agent, ready, runtime, timing)
            },
        );
    }
}
