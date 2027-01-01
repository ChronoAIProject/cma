use std::time::{Duration, SystemTime};

use layer2_core::agent_ownership::receiver_diagnostics::{with_root, Correlation, TARGET};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::work_retry::WorkRetryDecision;
use layer2_core::sandbox::{Agent, Sandbox, Workspace, Worktree};
use layer3_adapter::AdapterError;

use super::AgentWorker;

use cma_sandbox_ops::agent_worker::support::context;

#[cfg(test)]
#[path = "support/connection_diagnostics_tests.rs"]
mod diagnostics_tests;
pub(in crate::sandbox) mod effects;
#[cfg(test)]
#[path = "support/context_diagnostics_tests.rs"]
mod inspection_tests;
pub(in crate::sandbox) mod lifecycle_failure;
pub(super) use crate::sandbox::runtime_mapping::runtime_capabilities;
pub(super) use crate::sandbox::runtime_mapping::runtime_options;
use cma_sandbox_ops::agent_worker::support::mapping;
pub(in crate::sandbox) use cma_sandbox_ops::agent_worker::support::WorkerFailure;
pub(super) use cma_sandbox_ops::agent_worker::support::{
    adapter_failure, cleanup_failure, constructed, validate_lineage, validate_runtime_skills,
    validate_skills, AgentContext,
};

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

fn report_inspection(
    fields: &Correlation,
    operation: Option<MajorOpKind>,
    elapsed: std::time::Duration,
    parent_overlap: bool,
    error: Option<&AdapterError>,
) {
    let reason = error.map(|error| match error {
        AdapterError::Unavailable(_) => "runtime_unavailable",
        AdapterError::AccessRevoked => "authority_lost",
        AdapterError::StaleFence { .. } => "stale_fence",
        AdapterError::NativeClaimNotReady(_) => "native_claim_not_ready",
        AdapterError::RuntimeCapacity(_)
        | AdapterError::AtCapacity(_)
        | AdapterError::TransactionCleanupCapacityExhausted => "runtime_at_capacity",
        AdapterError::RuntimeContractMismatch(_) => "runtime_contract_mismatch",
        AdapterError::RuntimeStartupHold(_) => "runtime_startup_hold",
        AdapterError::RuntimeLedgerHold(_) => "runtime_ledger_hold",
        _ => "runtime_refused",
    });
    with_root(|| {
        tracing::info!(target: TARGET, parent: None,
            agent_sha256 = %fields.agent_sha256, sandbox_sha256 = fields.sandbox_sha256.as_deref(),
            instance_sha256 = %fields.instance_sha256, receiver_sha256 = fields.receiver_sha256.as_deref(),
            epoch = fields.epoch, operation = ?operation, elapsed_ms = elapsed.as_millis() as u64, parent_overlap,
            succeeded = error.is_none(), reason, "Agent runtime inspection completed");
    });
}

impl AgentWorker {
    pub(in crate::sandbox::agent_worker) async fn control_context(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> Result<AgentContext, WorkerFailure> {
        let (sandbox, workspace, worktree) =
            context::read_context_parents(self.dependencies.store.as_ref(), agent, None).await?;
        context::validate_context_parents(agent, &sandbox, &workspace, &worktree)?;
        // Use the same lineage rules as the unarmed control read. An in-flight
        // Start may need to be stopped before its Worktree is Ready.
        let expiry = self
            .config
            .inspection_refusal
            .as_ref()
            .and_then(|control| control.process_close_expiry(&sandbox.id));
        self.inspect_context(agent, sandbox, workspace, worktree, Some(lease), expiry)
            .await
    }

    pub(in crate::sandbox::agent_worker) async fn context(
        &self,
        agent: &Agent,
    ) -> Result<AgentContext, WorkerFailure> {
        self.context_with_parent(agent, None).await
    }

    pub(in crate::sandbox::agent_worker) async fn context_with_parent(
        &self,
        agent: &Agent,
        parent: Option<layer2_core::sandbox::Sandbox>,
    ) -> Result<AgentContext, WorkerFailure> {
        let (sandbox, workspace, worktree) =
            context::read_context_parents(self.dependencies.store.as_ref(), agent, parent).await?;
        context::validate_context_parents(agent, &sandbox, &workspace, &worktree)?;
        self.inspect_context(agent, sandbox, workspace, worktree, None, None)
            .await
    }

    async fn inspect_context(
        &self,
        agent: &Agent,
        sandbox: Sandbox,
        workspace: Workspace,
        worktree: Worktree,
        lease: Option<&ActiveOpLease>,
        inspection_expiry: Option<SystemTime>,
    ) -> Result<AgentContext, WorkerFailure> {
        let inspection = self.inspection_correlation(agent);
        let inspection_started = tokio::time::Instant::now();
        let attached = super::inspection_park::observe(
            agent,
            &sandbox,
            lease,
            inspection_expiry,
            crate::sandbox::runtime_attachment::inspect_bound_runtime(
                self.dependencies.adapter.as_ref(),
                &sandbox,
                &self.config.deployment_id,
            ),
        )
        .await;
        self.observe_runtime_startup(&sandbox, inspection_started, &attached);
        report_inspection(
            &inspection,
            lease.map(|lease| lease.op_kind),
            inspection_started.elapsed(),
            false,
            attached.as_ref().err(),
        );
        let (attached, runtime_status) = attached.map_err(adapter_failure)?;
        if let Some(lease) = lease {
            self.confirm_inspection(agent, &sandbox, lease).await?;
        }
        Ok(AgentContext {
            sandbox,
            workspace,
            worktree,
            runtime: attached,
            runtime_status,
        })
    }

    fn inspection_correlation(&self, agent: &Agent) -> Correlation {
        use layer2_core::agent_ownership::execution_authority;
        if let Some(authority) =
            execution_authority().filter(|authority| authority.token.agent_id == agent.id)
        {
            authority.observe_diagnostic_sandbox(agent.sandbox_id.as_str());
            return authority.receiver_correlation();
        }
        Correlation::new(
            &agent.id,
            Some(agent.sandbox_id.as_str()),
            self.config
                .ownership
                .as_ref()
                .map_or(self.config.holder.as_str(), |owner| {
                    owner.instance_id.as_str()
                }),
        )
    }
}
