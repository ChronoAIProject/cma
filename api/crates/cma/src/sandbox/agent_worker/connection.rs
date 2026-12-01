use std::sync::{Arc, Weak};
use std::time::SystemTime;

use layer2_core::agent_ownership::{execution_authority, WorkScope};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer2_core::sandbox::{Agent, AgentStatus, SandboxStatus, WorkspaceStatus};

use super::attempt::scoped_store_unavailable;
use super::support::effects::{AgentOperationClaim, ScopedAgentConnections};
use super::support::{AgentContext, WorkerFailure};
use super::{AgentWorker, ConnectionSweep};
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::store::MongoSandboxStore;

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

struct ScopedConnections {
    worker: Weak<AgentWorker>,
    store: Arc<MongoSandboxStore>,
}

impl AgentWorker {
    pub(crate) fn scoped_connections(
        self: &Arc<Self>,
        store: Arc<MongoSandboxStore>,
    ) -> Arc<dyn ScopedAgentConnections> {
        Arc::new(ScopedConnections {
            worker: Arc::downgrade(self),
            store,
        })
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for ScopedConnections {
    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connections(self.store.as_ref(), scope, now)
            .await
    }

    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connection_slice(self.store.as_ref(), scope, now, sweep)
            .await
    }

    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let authority = execution_authority()
            .filter(|authority| {
                authority.token.agent_id == receipt.agent_id
                    && Some(authority.token.epoch) == startup.receiver_epoch
                    && authority.is_current()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let target = LiveAgentTarget {
            agent_id: receipt.agent_id.clone(),
            conversation_id: receipt.conversation_id.clone(),
            runtime_generation: receipt.runtime_generation,
        };
        worker
            .attach_runtime_witness(
                self.store.as_ref(),
                &authority,
                &target,
                &startup.sandbox.id,
                Some((startup, receipt)),
            )
            .await?;
        if startup.first_command.is_some() {
            worker.wake_command_scheduler(&receipt.agent_id);
        }
        Ok(())
    }
}
