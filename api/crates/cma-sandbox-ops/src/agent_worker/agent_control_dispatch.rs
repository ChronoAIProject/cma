//! Route the admitted Agent operation to the original numbered effect.
use std::future::Future;

use cma_operation_runner::fenced_timeout::{
    ExecError, OperationContext, OperationResource, Outcome, RollbackCause,
    RESTART_AGENT_ROLLBACK_HEADROOM_MS,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentStatus},
    AgentId, SubjectId, WorkspaceId, WorktreeId,
};
use layer3_adapter::wire::v4::WorktreeTarget;

use super::{
    scoped_control_rules::{
        scoped_control_claim_route, scoped_restart_route, AgentControlLineage,
        ScopedAgentControlRoute, ScopedControlClaimRoute,
    },
    scoped_stop_delete::{
        dispatch_scoped_stop_delete, ScopedStopDeletePort, ScopedStopDeleteTarget,
    },
};

pub struct AgentControlClaim<'a> {
    pub operation: &'a OperationContext,
    pub status: AgentStatus,
    pub owner: &'a SubjectId,
    pub workspace: &'a WorkspaceId,
    pub worktree_id: &'a WorktreeId,
    pub worktree: &'a WorktreeTarget,
    pub home_identity: &'a str,
}

pub trait AgentControlDispatchPort: ScopedStopDeletePort {
    fn read_agent(
        &self,
        id: &AgentId,
    ) -> impl Future<Output = Result<Option<Agent>, SandboxStoreError>> + Send;

    fn restart_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> impl Future<Output = Result<Outcome, SandboxStoreError>> + Send;

    fn reserve_restart_rollback(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        cause: RollbackCause,
    ) -> impl Future<Output = Result<Outcome, SandboxStoreError>> + Send;

    fn restart(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
    ) -> impl Future<Output = Result<Outcome, SandboxStoreError>> + Send;
}

// formal: blocked — Read and qualify the original Agent claim before selecting the checked numbered effect. | Store and wall clock, Runner and provider ports | scoped_control_claim_route, scoped_restart_route | scoped_agent_control::stop_delete_dispatch_preserves_original_request_and_effect_order
pub async fn dispatch_agent_control(
    port: &impl AgentControlDispatchPort,
    claim: AgentControlClaim<'_>,
) -> Result<Outcome, ExecError<SandboxStoreError>> {
    let operation = claim.operation;
    let lease = &operation.lease;
    let OperationResource::Agent(id) = &operation.resource else {
        return Err(ExecError::MismatchedProof);
    };
    let id = AgentId(id.to_owned());
    let Some(agent) = port.read_agent(&id).await? else {
        return Ok(Outcome::Superseded);
    };
    let route = scoped_control_claim_route(
        AgentControlLineage {
            owner: agent.owner.as_str(),
            sandbox: agent.sandbox_id.as_str(),
            workspace: agent.workspace_id.as_str(),
            worktree: agent.worktree_id.as_str(),
            status: agent.status.as_str(),
        },
        AgentControlLineage {
            owner: claim.owner.as_str(),
            sandbox: operation.sandbox_id.as_str(),
            workspace: claim.workspace.as_str(),
            worktree: claim.worktree_id.as_str(),
            status: claim.status.as_str(),
        },
        lease.op_kind,
    );
    if route == ScopedControlClaimRoute::Superseded {
        return Ok(Outcome::Superseded);
    }
    let route = |clock| {
        scoped_restart_route(
            lease.op_kind,
            lease.phase,
            clock,
            lease.deadline_at_ms,
            RESTART_AGENT_ROLLBACK_HEADROOM_MS,
        )
    };
    let first = route(None);
    let next = if first == ScopedAgentControlRoute::ReadRestartClock {
        let now = port.clock_ms().ok_or(ExecError::InvalidDeadline)?;
        route(Some(now))
    } else {
        first
    };
    match next {
        ScopedAgentControlRoute::ExistingRestartRollback => {
            Ok(port.restart_rollback(&agent, lease).await?)
        }
        ScopedAgentControlRoute::ReserveRestartRollback => Ok(port
            .reserve_restart_rollback(&agent, lease, RollbackCause::Deadline)
            .await?),
        ScopedAgentControlRoute::Restart => Ok(port.restart(&agent, lease).await?),
        ScopedAgentControlRoute::StopOrDelete => {
            dispatch_scoped_stop_delete(
                port,
                ScopedStopDeleteTarget {
                    operation,
                    agent: &agent,
                    worktree: claim.worktree,
                    home_identity: claim.home_identity,
                },
            )
            .await
        }
        ScopedAgentControlRoute::ReadRestartClock => Err(ExecError::InvalidDeadline),
    }
}
