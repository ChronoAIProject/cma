use std::time::SystemTime;

use layer2_core::sandbox::store::AgentStartupClaim;

use super::AgentWorker;

impl AgentWorker {
    /// Record the first confirmed Ready write. Replayed publication must not
    /// call this again.
    pub(in crate::sandbox::agent_worker) fn startup_ready_committed(
        &self,
        claim: &AgentStartupClaim,
        publication_started: tokio::time::Instant,
    ) {
        if claim.agent.ready_at.is_some() {
            return;
        }
        self.schedule_completion_event(
            claim.agent.clone(),
            "ordinary",
            super::create_completion::runtime_path(&claim.agent, &claim.sandbox),
            super::create_completion::CompletionTiming {
                admission_ms: None,
                admitted_desktop: None,
                admitted_machine_included: None,
                ready_at: SystemTime::now(),
                publish_ready_ms: publication_started.elapsed().as_millis() as u64,
                startup_phases: self.take_startup_timing(&claim.agent.id),
            },
        );
    }
}
