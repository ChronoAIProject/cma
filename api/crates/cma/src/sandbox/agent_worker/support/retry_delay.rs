//! Apply the shared retry policy using the worker's existing configuration.
use super::{Agent, AgentWorker, WorkerFailure};
use layer2_core::sandbox::work_retry::WorkRetryDecision;
use std::time::Duration;

impl AgentWorker {
    pub(in crate::sandbox::agent_worker) fn failure_retry_delay(
        &self,
        agent: &Agent,
        failure: &WorkerFailure,
    ) -> Duration {
        self.retry_decision(agent, failure, self.config.retry_delay)
            .delay
    }

    pub(in crate::sandbox) fn retry_decision(
        &self,
        agent: &Agent,
        failure: &WorkerFailure,
        base: Duration,
    ) -> WorkRetryDecision {
        cma_sandbox_ops::agent_worker::support::retry_delay::retry_decision(
            agent,
            failure,
            base,
            self.config.work_retry_policy_enabled,
        )
    }
}
