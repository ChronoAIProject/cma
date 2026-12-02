//! A prepared conversation may publish its completed open and readiness atomically.
use crate::sandbox::agent_work::OriginalOpenReceipt;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentOrigin, AgentStatus, Sandbox, SandboxEventKind, Workspace, Worktree,
    WorktreeStatus,
};
use crate::seconds_from_rfc3339;

use super::{AgentStartupReady, AgentWorkMutation, SandboxStoreError};

/// Stack-local parent snapshots used by the worker's fresh runtime observation.
/// A store must compare and write-fence these in the publication transaction.
#[derive(Debug, Clone)]
pub struct PreparedAgentOpenContext {
    pub sandbox: Sandbox,
    pub workspace: Workspace,
    pub worktree: Worktree,
}

/// This validates the mutation shape, not preparation ownership or live attachment.
/// The caller supplies the independently verified Open proof. The store must
/// fence the prepared source, pinned request, and parents before committing.
pub fn validate_prepared_agent_open_ready(
    current: &Agent,
    tree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
    proof: &AgentStartupReady,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.agent;
    let lease = current
        .operation_lease()
        .filter(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == mutation.fence
                && lease.op_fence == current.operation_fence()
                && lease.owner_member == mutation.holder
        })
        .ok_or(SandboxStoreError::Conflict)?;
    let appended_ms = seconds_from_rfc3339(&mutation.appended_at)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1_000))
        .ok_or(SandboxStoreError::Conflict)?;
    let receipt = OriginalOpenReceipt::from_startup(
        lease.op_id.clone(),
        lease.originating_fence(),
        proof,
        mutation.appended_at.clone(),
    )
    .ok_or(SandboxStoreError::Conflict)?;
    let effect = lease
        .effect_keys(current.id.as_str())
        .supervisor_operation_key("open_agent_complete");
    let exact_lineage = tree.id == current.worktree_id
        && tree.workspace_id == current.workspace_id
        && tree.sandbox_id == current.sandbox_id
        && tree.owner == current.owner
        && tree.agent_id.as_ref() == Some(&current.id);
    if current.status != AgentStatus::Starting
        || current.requested_stop_reason.is_some()
        || current.ready_at.is_some()
        || !matches!(current.origin, AgentOrigin::Lifecycle { .. })
        || current
            .work
            .warm_conversation_id
            .as_deref()
            .is_none_or(str::is_empty)
        || current.work.original_open.is_some()
        || current.work.resolved_skills.as_deref() != Some(&[])
        || !current.profile.content.skills.is_empty()
        || current.conversation.settings.is_some()
        || current.conversation.conversation_id.is_some()
        || current.conversation.runtime_generation.is_some()
        || !current.work.live_skills.is_empty()
        || actual_last_seq != current.conversation.last_seq
        || current.revision != mutation.expected_agent_revision
        || tree.status != WorktreeStatus::Creating
        || !exact_lineage
        || proof.agent_id != current.id
        || proof.authority_fence != lease.op_fence
        || proof.effect_key != effect.as_str()
        || proof.runtime_generation != 1
        || current.work.warm_conversation_id.as_deref() != Some(proof.conversation_id.as_str())
        || proof.worktree_path != tree.path
        || proof.worktree_branch != format!("cma/{}-{effect}", tree.name)
        || proof.worktree_base_commit != tree.base_commit
        || seconds_from_rfc3339(&current.updated_at)
            .zip(seconds_from_rfc3339(&mutation.appended_at))
            .is_none_or(|(updated, appended)| updated > appended)
        || appended_ms >= lease.lease_until_ms
        || appended_ms >= lease.deadline_at_ms
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut expected = current.clone();
    expected.conversation.conversation_id = current.work.warm_conversation_id.clone();
    expected.conversation.runtime_generation = Some(1);
    expected.work.cleanup_debt.clear();
    expected.work.original_open = Some(receipt);
    expected.work.settle(mutation.appended_at.clone());
    expected
        .transition(AgentStatus::Ready, mutation.appended_at.clone(), None)
        .map_err(|_| SandboxStoreError::Conflict)?;
    expected.conversation.last_seq = current
        .conversation
        .last_seq
        .checked_add(2)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let mut ready_tree = tree.clone();
    ready_tree.branch.clone_from(&proof.worktree_branch);
    ready_tree
        .transition(WorktreeStatus::Ready)
        .map_err(|_| SandboxStoreError::Conflict)?;
    let logs = vec![
        AgentLogKind::ConversationOpened {
            conversation_id: expected
                .conversation
                .conversation_id
                .clone()
                .ok_or(SandboxStoreError::Conflict)?,
            runtime_generation: 1,
        },
        AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Ready,
        },
    ];
    if next != &expected
        || mutation.agent_logs != logs
        || mutation.sandbox_event
            != Some(SandboxEventKind::AgentStatusChanged {
                agent_id: current.id.clone(),
                from: AgentStatus::Starting,
                to: AgentStatus::Ready,
            })
        || mutation.worktree.as_ref().is_none_or(|versioned| {
            versioned.expected_revision != tree.revision || versioned.worktree != ready_tree
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Identify the eventless prepared-resource publication, whose caller must
/// independently authenticate the paired runtime receipt.
pub fn is_prepared_agent_replay_pair(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let mut expected = current.clone();
    let Some(revision) = current.revision.checked_add(1) else {
        return false;
    };
    expected.revision = revision;
    expected.updated_at.clone_from(&mutation.appended_at);
    current.status == AgentStatus::Starting
        && matches!(current.origin, AgentOrigin::Lifecycle { .. })
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StartAgent
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence == current.operation_fence()
                && lease.op_fence == mutation.fence
                && lease.owner_member == mutation.holder
        })
        && current.work.warm_conversation_id.is_some()
        && current.work.resolved_skills.as_deref() == Some(&[])
        && current.profile.content.skills.is_empty()
        && current.work.original_open.is_none()
        && current.work.cleanup_debt.is_empty()
        && current.conversation.conversation_id.is_none()
        && current.conversation.runtime_generation.is_none()
        && mutation.expected_agent_revision == current.revision
        && mutation.agent == expected
        && mutation.worktree.is_none()
        && mutation.sandbox_event.is_none()
        && mutation.agent_logs.is_empty()
}
