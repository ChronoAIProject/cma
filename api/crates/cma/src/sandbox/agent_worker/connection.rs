use std::time::SystemTime;

use layer2_core::agent_ownership::WorkScope;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, AgentStatus, SandboxStatus, WorkspaceStatus};

use super::attempt::scoped_store_unavailable;
use super::support::{AgentContext, WorkerFailure};
use super::{AgentWorker, ConnectionSweep};

impl super::AgentWorkerConfig {
    pub(crate) fn with_parent_not_ready_pacing(mut self, enabled: bool) -> Self {
        self.parent_not_ready_pacing_enabled = enabled;
        self
    }
}

impl AgentWorker {
    pub(crate) async fn reconcile_connections_in(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        if scope.buckets.is_empty() {
            return Ok(0);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_in(scope, now)
            .await
    }

    pub(crate) async fn reconcile_connection_slice_in(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        if scope.buckets.is_empty() {
            *sweep = ConnectionSweep::default();
            return Ok(true);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_slice_in(scope, now, sweep)
            .await
    }

    pub(super) async fn connection_context(
        &self,
        agent: &Agent,
    ) -> Result<AgentContext, WorkerFailure> {
        if !matches!(
            agent.status,
            AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
        ) || agent.requested_stop_reason.is_some()
        {
            return Err(WorkerFailure::terminal(
                "agent_connection_state_invalid",
                "connection publication requires an attachable live agent without stop intent",
            ));
        }
        let context = self.context(agent).await?;
        if (context.sandbox.status != SandboxStatus::Active
            && !context.sandbox.restored_connection_is_ready(agent))
            || context.workspace.status != WorkspaceStatus::Ready
            || context.worktree.status != layer2_core::sandbox::WorktreeStatus::Ready
        {
            return Err(WorkerFailure::retryable(
                "agent_parent_not_ready",
                "the sandbox, workspace, or worktree is not ready for connection publication",
            ));
        }
        Ok(context)
    }
}
