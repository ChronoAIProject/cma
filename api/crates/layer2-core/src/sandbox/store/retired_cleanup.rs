use crate::sandbox::agent_worktree_recovery::exact_recorded_worktree_debt;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentStatus, Sandbox, SandboxStatus, Worktree, WorktreeStatus};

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
pub fn retired_sandbox_cleanup_is_absent(agent: &Agent, sandbox: &Sandbox) -> bool {
    agent.work.cleanup_debt.is_empty() && validate_retired_cleanup_parent(agent, sandbox).is_ok()
}

/// A released Sandbox home can settle the exact interrupted first Worktree addition in its lineage.
pub fn validate_retired_initial_worktree_cleanup(
    agent: &Agent,
    worktree: &Worktree,
    sandbox: &Sandbox,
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
    if !matches!(agent.work.cleanup_debt.as_slice(), [debt] if exact_recorded_worktree_debt(debt, worktree))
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

fn validate_retired_cleanup_parent(
    agent: &Agent,
    sandbox: &Sandbox,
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
