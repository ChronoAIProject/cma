//! Construct and confirm the original numbered Agent control claim.
use std::future::Future;

use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget,
};
use cma_sandbox_domain::lease::ActiveOpLease;
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{store::SandboxStoreError, Agent, AgentStatus, Sandbox, Workspace, Worktree},
    AgentId, SubjectId, WorkspaceId, WorktreeId,
};
use layer3_adapter::wire::v4::WorktreeTarget;

use super::scoped_control_rules::{
    scoped_control_claim_read, scoped_control_claim_runtime, scoped_control_confirmation,
    ScopedControlConfirmation,
};

pub type AgentControlRows = (
    Agent,
    Sandbox,
    Workspace,
    Worktree,
    ActiveOpLease,
    AgentStatus,
    u64,
);

pub struct NumberedAgentControl {
    pub context: OperationContext,
    pub owner: SubjectId,
    pub status: AgentStatus,
    pub workspace_id: WorkspaceId,
    pub worktree_id: WorktreeId,
    pub worktree: WorktreeTarget,
    pub home_identity: String,
}

// formal: blocked — Poll the original control claim only for ordinary work, then bind its exact runtime before observing the Home. | Store future and retained Home attachment | scoped_control_claim_read, scoped_control_claim_runtime | scoped_agent_control::control_store_claim_preserves_original_fields_and_lazy_read
pub async fn claim_agent_control(
    workspace_wait_revision: Option<u64>,
    read: impl Future<Output = Result<Option<AgentControlRows>, SandboxStoreError>>,
) -> Result<Option<NumberedAgentControl>, SandboxStoreError> {
    if !scoped_control_claim_read(workspace_wait_revision) {
        return Ok(None);
    }
    let Some((agent, sandbox, workspace, tree, lease, status, owner_epoch)) = read.await? else {
        return Ok(None);
    };
    let invalid =
        || SandboxStoreError::InvalidTransaction("Agent control claim lacks a retained runtime");
    let (runtime, generation, boot) =
        scoped_control_claim_runtime(sandbox.runtime.as_ref().map(|binding| {
            (
                binding.runtime_id.as_str(),
                binding.provision_generation,
                binding.boot_id.as_deref(),
            )
        }))
        .ok_or_else(invalid)?;
    let home_identity = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or_else(invalid)?
        .identity()
        .map_err(|_| invalid())?;
    let context = OperationContext {
        sandbox_id: sandbox.id,
        resource: OperationResource::Agent(agent.id.to_string()),
        owner_epoch,
        runtime_generation: generation,
        attempt: agent.work.attempts,
        quiescence_target: QuiescenceTarget::AgentSlot {
            runtime_id: runtime.to_owned(),
            boot_id: boot.to_owned(),
            slot: agent.id.to_string(),
            authority_fence: lease.op_fence,
        },
        lease,
    };
    Ok(Some(NumberedAgentControl {
        context,
        status,
        owner: agent.owner,
        workspace_id: workspace.id,
        worktree_id: tree.id,
        worktree: WorktreeTarget {
            workspace: workspace.name,
            name: tree.name,
        },
        home_identity,
    }))
}

// formal: blocked — Observe the original task-local owner only for an Agent resource, and poll the durable claim only after owner qualification. | runtime ownership observation and Store future | scoped_control_confirmation | scoped_agent_control::control_store_confirmation_reads_only_the_original_owner
pub async fn confirm_agent_control<Read>(
    original: &OperationContext,
    observe_owner: impl FnOnce() -> Option<OwnershipToken>,
    read: impl FnOnce(AgentId) -> Read,
) -> Result<Confirmed<()>, SandboxStoreError>
where
    Read: Future<Output = Result<bool, SandboxStoreError>>,
{
    let OperationResource::Agent(id) = &original.resource else {
        return Ok(Confirmed::Superseded);
    };
    let owner = observe_owner();
    let qualify = |store| {
        scoped_control_confirmation(
            Some(id),
            &original.lease.owner_member,
            original.owner_epoch,
            owner.as_ref().map(|owner| {
                (
                    owner.agent_id.as_str(),
                    owner.instance_id.as_str(),
                    owner.epoch,
                )
            }),
            store,
        )
    };
    let outcome = match qualify(None) {
        ScopedControlConfirmation::ReadStore(agent) => {
            let matched = read(AgentId(agent.to_owned())).await?;
            qualify(Some(matched))
        }
        refusal => refusal,
    };
    Ok(match outcome {
        ScopedControlConfirmation::Applied => Confirmed::Applied(()),
        ScopedControlConfirmation::StaleFence => Confirmed::StaleFence,
        ScopedControlConfirmation::Superseded | ScopedControlConfirmation::ReadStore(_) => {
            Confirmed::Superseded
        }
    })
}
