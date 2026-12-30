//! Explicit recovery of a never-started Agent without touching indeterminate Git data.

use cma_sandbox_domain::{
    is_indeterminate_checkout, is_numbered_checkout_failure, recovery_startup_id, valid_operation,
};

use super::lifecycle::{ActiveOpLease, MajorOpKind};
use super::store::AgentControlStoreError;
use super::{
    Agent, AgentCleanupDebt, AgentOrigin, AgentStatus, FirstMessageDelivery, Sandbox,
    SandboxModelError, SandboxStatus, TypedFailure, Workspace, WorkspaceStatus, Worktree,
    WorktreeStatus,
};
use crate::{Caller, Capability, WorktreeId};

use super::worktree_recovery_records::worktree_add_digest;
pub use super::worktree_recovery_records::{AgentWorktreeRecovery, WorktreeAddFailureEvidence};

pub struct AgentWorktreeRecoveryContext<'a> {
    pub agent: &'a Agent,
    pub worktree: &'a Worktree,
    pub workspace: &'a Workspace,
    pub sandbox: &'a Sandbox,
    pub caller: &'a Caller,
    pub live_agents: u8,
}

#[derive(Debug, Clone)]
pub struct AgentWorktreeRecoveryMutation {
    pub agent: Agent,
    pub retained_worktree: Worktree,
    pub successor_worktree: Worktree,
    pub workspace: Workspace,
}

/// Fingerprint the disputed checkout using the Worktree recovery receipt format.
pub fn worktree_add_cleanup_debt(workspace: &Workspace, worktree: &Worktree) -> AgentCleanupDebt {
    AgentCleanupDebt::worktree(
        format!("worktree:{}:{}:add:v1", workspace.name, worktree.name),
        worktree_add_digest(&workspace.name, worktree),
    )
}

pub(super) fn exact_recorded_worktree_debt(debt: &AgentCleanupDebt, worktree: &Worktree) -> bool {
    WorktreeAddFailureEvidence::from_debt(debt)
        .is_some_and(|evidence| evidence.matches_recorded_worktree(worktree))
}

/// Run only inside the store's transaction/lock. `None` is a durable idempotent
/// replay, including after a later delete; it must never resurrect that Agent.
pub fn plan_agent_worktree_recovery(
    context: AgentWorktreeRecoveryContext<'_>,
    operation_id: &str,
    successor_id: &WorktreeId,
    now: String,
) -> Result<Option<AgentWorktreeRecoveryMutation>, AgentControlStoreError> {
    use AgentControlStoreError as Error;
    let AgentWorktreeRecoveryContext {
        agent,
        worktree,
        workspace,
        sandbox,
        caller,
        live_agents,
    } = context;
    let admin = caller.authorization.allows(Capability::ControlAnySandbox);
    if !admin
        && (!caller.authorization.allows(Capability::UseOwnSandboxes)
            || caller.subject != agent.owner)
    {
        return Err(Error::NotFound);
    }
    agent
        .validate_worktree_recoveries()
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    if !valid_operation(operation_id) || crate::seconds_from_rfc3339(&now).is_none() {
        return Err(Error::WorktreeRecoveryConflict);
    }
    if let Some(attempt) = agent
        .work
        .worktree_recoveries
        .iter()
        .find(|a| a.operation_id == operation_id)
    {
        return if attempt.requested_by == caller.subject {
            Ok(None)
        } else {
            Err(Error::WorktreeRecoveryConflict)
        };
    }
    let no_started_effects = agent.ready_at.is_none()
        && agent.conversation.conversation_id.is_none()
        && agent.conversation.runtime_generation.is_none()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.operation.is_none()
        && agent.conversation.queued_messages.is_empty()
        && agent.conversation.observations.is_empty()
        && agent.work.receipts.is_empty()
        && (agent.work.resolved_skills.is_none()
            || (agent.operation_fence() > 0
                && agent
                    .failure
                    .as_ref()
                    .is_some_and(is_numbered_checkout_failure)))
        && agent.work.warm_conversation_id.is_none()
        && agent.work.live_skills.is_empty()
        && agent
            .conversation
            .first_message
            .as_ref()
            .is_none_or(|message| {
                message.state == FirstMessageDelivery::Queued
                    && message.attempt == 0
                    && message.recovery_generation == 0
                    && message.fence_sequence == 0
                    && message.dispatch_generation == 0
                    && message.turn_sequence.is_none()
                    && message.dispatch_fenced_at.is_none()
                    && message.write_confirmed_at.is_none()
                    && message.execution_observed_at.is_none()
                    && message.completed_at.is_none()
                    && message.failed_at.is_none()
                    && message.failure.is_none()
                    && message.validate().is_ok()
            });
    if !no_started_effects
        || agent.status != AgentStatus::Failed
        || !matches!(
            agent.origin,
            AgentOrigin::Manual | AgentOrigin::WorkspaceProfile { .. }
        )
        || agent.operation_lease().is_some()
        || agent.work.lease.is_some()
        || agent.work.cleanup_not_before.is_some()
        || agent.requested_stop_reason.is_some()
        || agent.stop_reason.is_some()
        || agent.stopped_at.is_some()
        || agent.deleted_at.is_some()
        || agent.work.worktree_recoveries.len() >= 64
        || agent.work.cleanup_debt.len() != 1
        || agent
            .failure
            .as_ref()
            .is_none_or(|failure| !is_indeterminate_checkout(failure))
        || agent.id
            != *worktree
                .agent_id
                .as_ref()
                .ok_or(Error::WorktreeRecoveryConflict)?
        || agent.worktree_id != worktree.id
        || agent.workspace_id != workspace.id
        || agent.sandbox_id != sandbox.id
        || agent.owner != sandbox.owner
        || worktree.status != WorktreeStatus::Failed
        || workspace.status != WorkspaceStatus::Ready
        || workspace.resolved_commit.is_none()
        || !workspace.work_is_settled()
        || workspace.removed_at.is_some()
        || workspace.owner != agent.owner
        || workspace.sandbox_id != sandbox.id
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || sandbox.lifecycle.runtime_provision.is_some()
        || sandbox.lifecycle.home_recovery.is_some()
        || sandbox.lifecycle.unpublished_recovery.is_some()
        || sandbox.lifecycle.failed_provision.is_some()
        || sandbox.work.lease.is_some()
    {
        return Err(Error::WorktreeRecoveryConflict);
    }
    worktree
        .validate_prerequisites(workspace)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let debt = WorktreeAddFailureEvidence::from_debt(&agent.work.cleanup_debt[0])
        .filter(|evidence| evidence.matches(worktree, &workspace.name))
        .ok_or(Error::WorktreeRecoveryConflict)?;
    if successor_id == &worktree.id
        || agent
            .work
            .worktree_recoveries
            .iter()
            .any(|a| &a.original_worktree.id == successor_id)
        || workspace.next_worktree_number
            <= worktree.name[3..]
                .parse::<u64>()
                .map_err(|_| Error::WorktreeRecoveryConflict)?
    {
        return Err(Error::WorktreeRecoveryConflict);
    }
    if live_agents >= sandbox.limits.max_agents_per_workspace {
        return Err(Error::LimitReached {
            limit: sandbox.limits.max_agents_per_workspace,
            live: live_agents,
        });
    }
    let mut next_workspace = workspace.clone();
    let name = format!("wt-{}", workspace.next_worktree_number);
    next_workspace.next_worktree_number = workspace
        .next_worktree_number
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    next_workspace.revision = workspace.revision.checked_add(1).ok_or(Error::Conflict)?;
    let successor = Worktree {
        id: successor_id.clone(),
        workspace_id: workspace.id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: agent.owner.clone(),
        path: format!("{}/.worktrees/{name}", workspace.path),
        branch: format!("cma/{name}"),
        name,
        base_commit: worktree.base_commit.clone(),
        status: WorktreeStatus::Creating,
        agent_id: Some(agent.id.clone()),
        revision: 1,
    };
    successor
        .validate_prerequisites(workspace)
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let mut next = agent.clone();
    next.work.worktree_recoveries.push(AgentWorktreeRecovery {
        operation_id: operation_id.into(),
        requested_by: caller.subject.clone(),
        admitted_at: now.clone(),
        original_worktree: worktree.clone(),
        original_failure: agent.failure.clone().expect("validated failure"),
        original_cleanup_debt: debt,
        original_agent_revision: agent.revision,
        original_log_sequence: agent.conversation.last_seq,
        original_next_fence: agent.work.next_fence,
        successor_worktree_id: successor.id.clone(),
    });
    next.worktree_id = successor.id.clone();
    next.status = AgentStatus::Starting;
    next.failure = None;
    next.updated_at = now.clone();
    next.revision = agent.revision.checked_add(1).ok_or(Error::Conflict)?;
    next.work.next_fence = agent
        .work
        .next_fence
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    next.work.cleanup_debt.clear(); // Exact original debt remains in the immutable archive above.
    let at_ms = crate::seconds_from_rfc3339(&now)
        .and_then(|seconds| seconds.checked_mul(1000))
        .and_then(|millis| i64::try_from(millis).ok())
        .ok_or(Error::WorktreeRecoveryConflict)?;
    let start_id = recovery_startup_id(agent, &caller.subject, operation_id);
    let mut startup = ActiveOpLease::successor(
        None,
        start_id,
        MajorOpKind::StartAgent,
        "unclaimed".into(),
        at_ms,
    )
    .ok_or(Error::Conflict)?;
    startup.op_fence = agent
        .operation_fence()
        .max(agent.work.next_fence)
        .checked_add(1)
        .ok_or(Error::Conflict)?;
    startup.lease_until_ms = at_ms;
    next.work.settle(now);
    next.hydrate_operation_lease(Some(startup));
    next.validate_worktree_recoveries()
        .map_err(|e| Error::Corrupt(e.to_string()))?;
    let mut retained_worktree = worktree.clone();
    retained_worktree.agent_id = None;
    retained_worktree.revision = worktree.revision.checked_add(1).ok_or(Error::Conflict)?;
    Ok(Some(AgentWorktreeRecoveryMutation {
        agent: next,
        retained_worktree,
        successor_worktree: successor,
        workspace: next_workspace,
    }))
}
