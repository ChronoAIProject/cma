//! Bounded admission enrichment after the Ready publication.
use super::*;
use cma_sandbox_ops::agent_worker::{completion_lookup, startup_publication};
use layer2_core::sandbox::store::AgentStartupClaim;

impl AgentWorker {
    // formal: blocked — Use the existing optional test lookup or the concrete Store read. | Test mutex and AgentLifecycleStore | create_completion_tests::admission_lookup_saturation_keeps_ready_path_nonwaiting_and_falls_back_once
    fn completion_admission(&self, agent: Agent) -> CompletionAdmissionFuture {
        #[cfg(test)]
        if let Some(lookup) = self
            .completion_admission_lookup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return lookup(agent);
        }
        let store = self.dependencies.store.clone();
        Box::pin(async move { store.agent_create_admission(&agent).await })
    }

    #[cfg(test)]
    pub(crate) fn set_completion_admission_lookup<F, Fut>(&self, lookup: F)
    where
        F: Fn(Agent) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<AgentCreateAdmission>, SandboxStoreError>>
            + Send
            + 'static,
    {
        let lookup: CompletionAdmissionLookup = Arc::new(move |agent| Box::pin(lookup(agent)));
        *self
            .completion_admission_lookup
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(lookup);
    }

    #[cfg(test)]
    pub(crate) fn schedule_completion_event_for_test(&self, agent: Agent) {
        self.schedule_completion_event(
            agent,
            "ordinary",
            "unknown",
            create_completion::CompletionTiming {
                admission_ms: None,
                admitted_desktop: None,
                admitted_machine_included: None,
                ready_at: SystemTime::now(),
                publish_ready_ms: 0,
                startup_phases: None,
            },
        );
    }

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

    // formal: core — Supply the existing lookup, semaphore and telemetry context to Ops. | cma_sandbox_ops::agent_worker::completion_lookup::schedule_completion_event
    pub(super) fn schedule_completion_event(
        &self,
        agent: Agent,
        ready_path: &'static str,
        runtime_path: &'static str,
        timing: create_completion::CompletionTiming,
    ) {
        completion_lookup::schedule_completion_event(
            &self.completion_admission_slots,
            |agent| self.completion_admission(agent),
            agent,
            ready_path,
            runtime_path,
            timing,
        );
    }
}
