use crate::agent::Agent;
use crate::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{ProviderRequest, Sandbox};
use crate::status::{AgentStatus, SandboxStatus, WorktreeStatus};
use crate::worktree::Worktree;
use crate::worktree_recovery_records::WorktreeAddFailureEvidence;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetiredCleanupRefusal {
    AgentState,
    ParentNotFinal,
    HomeNotReleased,
    DebtMismatch,
    PriorStartup,
    QueuedInput,
    LineageMismatch,
    WorktreeState,
}

/// Completed retirement removes the entire runtime. Interrupted turns may remain as history.
// formal: open — Prove empty cleanup debt and the complete parent finality decision.
pub fn retired_sandbox_cleanup_is_absent<Request: ProviderRequest>(
    agent: &Agent,
    sandbox: &Sandbox<Request>,
) -> bool {
    agent.work.cleanup_debt.is_empty() && validate_retired_cleanup_parent(agent, sandbox).is_ok()
}

/// A released Sandbox home can settle the exact interrupted first Worktree addition in its lineage.
// formal: open — Prove the existing Home, lineage, debt, startup and Worktree refusal order.
pub fn validate_retired_initial_worktree_cleanup<Request: ProviderRequest>(
    agent: &Agent,
    worktree: &Worktree,
    sandbox: &Sandbox<Request>,
) -> Result<(), RetiredCleanupRefusal> {
    validate_retired_cleanup_parent(agent, sandbox)?;
    if sandbox
        .lifecycle
        .home
        .as_ref()
        .is_none_or(|home| !home.released)
    {
        return Err(RetiredCleanupRefusal::HomeNotReleased);
    }
    if worktree.id != agent.worktree_id
        || worktree.workspace_id != agent.workspace_id
        || worktree.sandbox_id != sandbox.id
        || worktree.owner != agent.owner
        || worktree.agent_id.as_ref() != Some(&agent.id)
    {
        return Err(RetiredCleanupRefusal::LineageMismatch);
    }
    if !matches!(agent.work.cleanup_debt.as_slice(), [debt] if WorktreeAddFailureEvidence::from_debt(debt)
        .is_some_and(|evidence| evidence.matches_recorded_worktree(worktree)))
    {
        return Err(RetiredCleanupRefusal::DebtMismatch);
    }
    if !agent.work.receipts.is_empty()
        || agent.work.warm_conversation_id.is_some()
        || agent.ready_at.is_some()
        || agent.conversation.conversation_id.is_some()
        || agent.conversation.runtime_generation.is_some()
        || agent.conversation.active_turn.is_some()
        || agent.conversation.operation.is_some()
    {
        return Err(RetiredCleanupRefusal::PriorStartup);
    }
    if !matches!(
        worktree.status,
        WorktreeStatus::Failed | WorktreeStatus::Removing
    ) {
        return Err(RetiredCleanupRefusal::WorktreeState);
    }
    Ok(())
}

// formal: open — Prove the exact deleting Agent, queued input, lineage and retired parent refusal order.
fn validate_retired_cleanup_parent<Request: ProviderRequest>(
    agent: &Agent,
    sandbox: &Sandbox<Request>,
) -> Result<(), RetiredCleanupRefusal> {
    if agent.status != AgentStatus::Deleting
        || agent.operation_lease().is_none_or(|lease| {
            lease.op_kind != MajorOpKind::DeleteAgent || lease.phase != OpExecPhase::Executing
        })
    {
        return Err(RetiredCleanupRefusal::AgentState);
    }
    if !agent.conversation.queued_messages.is_empty() {
        return Err(RetiredCleanupRefusal::QueuedInput);
    }
    if agent.sandbox_id != sandbox.id || agent.owner != sandbox.owner {
        return Err(RetiredCleanupRefusal::LineageMismatch);
    }
    if sandbox.status != SandboxStatus::Retired
        || sandbox.retired_at.is_none()
        || sandbox.runtime.is_some()
        || sandbox.lifecycle.suspended_runtime.is_some()
        || sandbox.lifecycle.runtime_provision.is_some()
        || sandbox
            .operation_lease()
            .is_some_and(|lease| lease.op_kind != MajorOpKind::RetireSandbox)
        || sandbox.validate().is_err()
    {
        return Err(RetiredCleanupRefusal::ParentNotFinal);
    }
    Ok(())
}
