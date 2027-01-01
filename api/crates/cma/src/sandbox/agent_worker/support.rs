use std::time::Duration;

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::work_retry::WorkRetryDecision;
use layer2_core::sandbox::{Agent, Sandbox, Workspace, Worktree};
use layer3_adapter::AdapterError;

use super::AgentWorker;

mod context;
pub(in crate::sandbox) mod effects;
pub(in crate::sandbox) mod lifecycle_failure;
pub(super) use crate::sandbox::runtime_mapping::runtime_capabilities;
pub(super) use crate::sandbox::runtime_mapping::runtime_options;
use cma_sandbox_ops::agent_worker::support::mapping;
pub(in crate::sandbox) use cma_sandbox_ops::agent_worker::support::WorkerFailure;
pub(super) use cma_sandbox_ops::agent_worker::support::{
    adapter_failure, cleanup_failure, constructed, validate_lineage, validate_runtime_skills,
    validate_skills, AgentContext,
};
use cma_sandbox_ops::agent_worker::support::{missing_parent, parent_store_failure};

impl AgentWorker {
    // formal: core — Read the delay from the existing retry decision. | retry_decision
    pub(in crate::sandbox::agent_worker) fn failure_retry_delay(
        &self,
        agent: &Agent,
        failure: &WorkerFailure,
    ) -> Duration {
        self.retry_decision(agent, failure, self.config.retry_delay)
            .delay
    }

    // formal: core — Supply the original Agent, failure and worker flag to the retry policy. | cma_sandbox_ops::agent_worker::support::retry_delay::retry_decision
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
