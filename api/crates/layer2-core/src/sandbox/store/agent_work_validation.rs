use super::agent_work_identity::{immutable_agent_fields_changed, validate_agent_delta};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, Sandbox, SandboxEventKind, SandboxStatus,
    Worktree, WorktreeStatus,
};
use crate::seconds_from_rfc3339;
use layer3_adapter::wire::v4::{PurgeAgentSlotResponse, StopAgentResponse};

use super::agent_work_evidence_validation::{
    open_intent_matches, validate_evidence, validate_histories,
};
use super::agent_work_transition_validation::{
    classify_publication, validate_position, PublicationKind,
};
use super::agent_worktree_validation::validate_worktree_delta;
use super::retired_cleanup::{
    retired_sandbox_cleanup_is_absent, validate_retired_initial_worktree_cleanup,
};
use super::{AgentWorkMutation, SandboxStoreError, VersionedWorktree};

impl AgentWorkMutation {
    /// Validate the database projection of an independently authenticated Stop receipt.
    /// The store still fences the runtime, parents and current receiver owner.
    pub fn validate_stopped(
        &self,
        current: &Agent,
        worktree: &Worktree,
        actual_last_seq: u64,
        response: &StopAgentResponse,
    ) -> Result<(), SandboxStoreError> {
        let lease = self.control_lease(
            current,
            worktree,
            actual_last_seq,
            AgentStatus::Stopping,
            MajorOpKind::StopAgent,
        )?;
        if response.authority_fence != lease.op_fence
            || response.receipt.slot.as_str() != current.id.as_str()
            || response.receipt.rt_op_id
                != lease
                    .effect_keys(current.id.as_str())
                    .supervisor_operation_key("stop_agent")
                    .as_str()
            || response.receipt.live_processes != 0
        {
            return Err(SandboxStoreError::Conflict);
        }
        let reason = current
            .requested_stop_reason
            .clone()
            .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        let mut logs = if reason == AgentStopReason::Owner {
            next.settle_owner_stop(&self.appended_at)
                .map_err(|_| SandboxStoreError::Conflict)?
        } else {
            Vec::new()
        };
        if next.conversation.active_turn.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        next.work.settle(self.appended_at.clone());
        next.transition(
            AgentStatus::Stopped,
            self.appended_at.clone(),
            Some(reason.clone()),
        )
        .map_err(|_| SandboxStoreError::Conflict)?;
        let tree = if worktree.status == WorktreeStatus::Creating {
            let mut failed = worktree.clone();
            failed
                .transition(WorktreeStatus::Failed)
                .map_err(|_| SandboxStoreError::Conflict)?;
            Some(VersionedWorktree {
                expected_revision: worktree.revision,
                worktree: failed,
            })
        } else if matches!(
            worktree.status,
            WorktreeStatus::Ready | WorktreeStatus::Failed
        ) {
            None
        } else {
            return Err(SandboxStoreError::Conflict);
        };
        logs.push(AgentLogKind::Stopped {
            reason: reason.as_str().into(),
        });
        self.validate_control_projection(
            next,
            tree.as_ref(),
            logs,
            SandboxEventKind::AgentStatusChanged {
                agent_id: current.id.clone(),
                from: AgentStatus::Stopping,
                to: AgentStatus::Stopped,
            },
        )
    }

    /// Validate the database projection of an independently authenticated Purge receipt.
    pub fn validate_deleted(
        &self,
        current: &Agent,
        worktree: &Worktree,
        actual_last_seq: u64,
        response: &PurgeAgentSlotResponse,
    ) -> Result<(), SandboxStoreError> {
        let lease = self.control_lease(
            current,
            worktree,
            actual_last_seq,
            AgentStatus::Deleting,
            MajorOpKind::DeleteAgent,
        )?;
        if response.authority_fence != lease.op_fence
            || response.receipt.slot.as_str() != current.id.as_str()
            || response.receipt.rt_op_id
                != lease
                    .effect_keys(current.id.as_str())
                    .supervisor_operation_key("purge_agent_slot")
                    .as_str()
            || current.conversation.active_turn.is_some()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = current.clone();
        next.work.cleanup_debt.clear();
        next.work.settle(self.appended_at.clone());
        next.transition(AgentStatus::Deleted, self.appended_at.clone(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let tree = if worktree.status == WorktreeStatus::Removed {
            None
        } else {
            let mut removed = worktree.clone();
            removed.status = WorktreeStatus::Removed;
            removed.revision = removed
                .revision
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?;
            Some(VersionedWorktree {
                expected_revision: worktree.revision,
                worktree: removed,
            })
        };
        self.validate_control_projection(
            next,
            tree.as_ref(),
            vec![AgentLogKind::Deleted],
            SandboxEventKind::AgentDeleted {
                agent_id: current.id.clone(),
            },
        )
    }

    fn control_lease<'a>(
        &self,
        current: &'a Agent,
        worktree: &Worktree,
        actual_last_seq: u64,
        status: AgentStatus,
        kind: MajorOpKind,
    ) -> Result<&'a ActiveOpLease, SandboxStoreError> {
        if current.conversation.last_seq != actual_last_seq {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let at = stamp(&self.appended_at)?;
        let at_ms = i64::try_from(at)
            .ok()
            .and_then(|at| at.checked_mul(1_000))
            .ok_or(SandboxStoreError::Conflict)?;
        if current.status != status
            || current.revision != self.expected_agent_revision
            || stamp(&current.updated_at)? > at
            || self.fence == 0
            || current.operation_fence() != self.fence
            || !worktree_matches_agent(worktree, current)
        {
            return Err(SandboxStoreError::Conflict);
        }
        current
            .operation_lease()
            .filter(|lease| {
                lease.op_kind == kind
                    && lease.phase == OpExecPhase::Executing
                    && lease.op_fence == self.fence
                    && lease.owner_member == self.holder
                    && at_ms < lease.lease_until_ms
            })
            .ok_or(SandboxStoreError::Conflict)
    }

    fn validate_control_projection(
        &self,
        mut next: Agent,
        tree: Option<&VersionedWorktree>,
        logs: Vec<AgentLogKind>,
        event: SandboxEventKind,
    ) -> Result<(), SandboxStoreError> {
        next.conversation.last_seq = next
            .conversation
            .last_seq
            .checked_add(logs.len() as u64)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        if self.agent != next
            || self.agent_logs != logs
            || self.sandbox_event.as_ref() != Some(&event)
            || self
                .worktree
                .as_ref()
                .map(|tree| (tree.expected_revision, &tree.worktree))
                != tree.map(|tree| (tree.expected_revision, &tree.worktree))
            || next.validate_conversation().is_err()
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }
}

/// Stores must read and write-fence both parents in the same transaction as this publication.
pub fn validate_agent_workspace_binding(
    current: &Agent,
    mutation: &AgentWorkMutation,
    sandbox: &Sandbox,
    workspace: &crate::sandbox::Workspace,
) -> Result<(), SandboxStoreError> {
    if !mutation
        .worktree
        .as_ref()
        .is_some_and(|tree| !tree.worktree.base_commit.is_empty())
        || current.status != AgentStatus::Starting
        || !current.has_no_runtime_effects()
    {
        return Ok(());
    }
    let exact_origin = matches!((&current.origin, &sandbox.origin),
        (crate::sandbox::AgentOrigin::Lifecycle { operation_id: agent_op },
        crate::sandbox::SandboxOrigin::Lifecycle { operation_id: parent_op }) if agent_op == parent_op);
    if !exact_origin
        || !current.has_no_runtime_effects()
        || current.owner != sandbox.owner
        || current.sandbox_id != sandbox.id
        || current.workspace_id != workspace.id
        || !crate::sandbox::lifecycle_bootstrap::bootstrap_workspace(sandbox, workspace)
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || workspace.status != crate::sandbox::WorkspaceStatus::Ready
        || workspace.resolved_commit.as_ref().is_none_or(|commit| {
            mutation
                .worktree
                .as_ref()
                .is_none_or(|next| &next.worktree.base_commit != commit)
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Validate one fenced lifecycle publication against its complete durable snapshot.
pub fn validate_agent_work_mutation(
    current: &Agent,
    current_worktree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
) -> Result<(), SandboxStoreError> {
    validate_mutation(current, current_worktree, actual_last_seq, mutation, false)
}

/// Validate cleanup whose process was already removed by the parent's durable teardown.
pub fn validate_agent_work_mutation_with_sandbox(
    current: &Agent,
    current_worktree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
    sandbox: &Sandbox,
) -> Result<(), SandboxStoreError> {
    validate_mutation(
        current,
        current_worktree,
        actual_last_seq,
        mutation,
        retiring_sandbox_process_is_absent(current, sandbox)
            || missing_runtime_stop_is_eligible(current, sandbox)
            || retired_sandbox_cleanup_is_absent(current, sandbox)
            || validate_retired_initial_worktree_cleanup(current, current_worktree, sandbox)
                .is_ok(),
    )
}

/// A retired-runtime close is not a runtime request receipt or a completed turn.
pub fn retiring_sandbox_process_is_absent(agent: &Agent, sandbox: &Sandbox) -> bool {
    agent.status == AgentStatus::Stopping
        // Parent retirement supplies cleanup authority independently of who
        // originally requested this stop. Preserve that original attribution.
        && matches!(
            agent.requested_stop_reason,
            Some(AgentStopReason::SandboxRetired | AgentStopReason::Owner | AgentStopReason::BindingRetired)
        )
        && agent.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StopAgent && lease.phase == OpExecPhase::Executing
                && lease.op_fence == agent.operation_fence()
        })
        && agent.work.cleanup_debt.is_empty()
        && agent.conversation.active_turn.is_none()
        && agent.conversation.queued_messages.is_empty()
        && agent.sandbox_id == sandbox.id
        && agent.owner == sandbox.owner
        && sandbox.status == SandboxStatus::Retiring
        && sandbox.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::RetireSandbox && lease.phase == OpExecPhase::Executing
        })
        && sandbox.runtime.is_none()
        && sandbox.lifecycle.suspended_runtime.is_none()
        && sandbox.lifecycle.runtime_provision.is_none()
        && sandbox.lifecycle.checkpoint_capture.is_none()
        && agent
            .conversation
            .runtime_generation
            .is_some_and(|generation| {
                // Runtime-loss parking advances the Agent fence without allocating a runtime.
                generation > 0
                    && sandbox.lifecycle.runtime_generation_high_water > 0
                    && sandbox
                        .lifecycle
                        .runtime_generation_high_water
                        .checked_add(1)
                        .is_some_and(|ceiling| generation <= ceiling)
            })
        && sandbox.validate().is_ok()
        && (sandbox
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| !home.released && home.attachment().is_some())
            || sandbox
                .lifecycle
                .checkpoints
                .latest
                .as_ref()
                .is_some_and(|checkpoint| {
                    checkpoint.conversations.iter().any(|conversation| {
                        conversation.agent_id == agent.id
                            && Some(&conversation.conversation_id)
                                == agent.conversation.conversation_id.as_ref()
                    })
                }))
}

pub use super::missing_runtime_stop::{
    missing_runtime_restart_teardown_is_eligible, missing_runtime_stop_is_eligible,
};

fn validate_mutation(
    current: &Agent,
    current_worktree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
    retired_process_absent: bool,
) -> Result<(), SandboxStoreError> {
    validate_publication_shape(current, current_worktree, actual_last_seq, mutation)?;
    if let Some(result) =
        super::agent_log_capacity::validate_failure(current, current_worktree, mutation)
    {
        return result;
    }
    if current.status == AgentStatus::Ready
        && current.operation_lease().is_none()
        && current
            .work
            .pending_skill()
            .is_some_and(|skill| skill.origin.is_some())
    {
        let at = stamp(&mutation.appended_at)?;
        if !current.work.owns(&mutation.holder, mutation.fence)
            || current.work.lease.as_ref().is_none_or(|lease| {
                stamp(&lease.expires_at).is_err()
                    || stamp(&lease.expires_at).is_ok_and(|expires| expires <= at)
            })
        {
            return Err(SandboxStoreError::Conflict);
        }
        return crate::sandbox::agent_live_skills::validate_install_work(
            current,
            current_worktree,
            mutation,
        );
    }
    validate_common(current, current_worktree, actual_last_seq, mutation)?;
    validate_position(current, current_worktree)?;
    validate_histories(current, &mutation.agent, &mutation.appended_at)?;
    let kind = classify_publication(current, current_worktree, mutation, retired_process_absent)?;
    validate_agent_delta(current, &mutation.agent, mutation, kind)?;
    validate_work_delta(current, mutation, kind)?;
    validate_worktree_delta(current_worktree, mutation, kind)?;
    validate_evidence(current, current_worktree, mutation, kind)
}

pub(super) fn validate_common(
    current: &Agent,
    worktree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
) -> Result<(), SandboxStoreError> {
    validate_publication_shape(current, worktree, actual_last_seq, mutation)?;
    let at = stamp(&mutation.appended_at)?;
    let at_ms = i64::try_from(at)
        .ok()
        .and_then(|at| at.checked_mul(1_000))
        .ok_or(SandboxStoreError::Conflict)?;
    if current.operation_lease().is_none_or(|lease| {
        lease.op_fence != current.operation_fence()
            || lease.op_fence != mutation.fence
            || lease.owner_member != mutation.holder
            || lease.phase != OpExecPhase::Executing
            || at_ms >= lease.lease_until_ms
            || (lease.op_kind == MajorOpKind::StartAgent && at_ms >= lease.deadline_at_ms)
    }) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn validate_publication_shape(
    current: &Agent,
    worktree: &Worktree,
    actual_last_seq: u64,
    mutation: &AgentWorkMutation,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.agent;
    let appended = stamp(&mutation.appended_at)?;
    let next_revision = mutation
        .expected_agent_revision
        .checked_add(1)
        .ok_or(SandboxStoreError::Conflict)?;
    let log_count = u64::try_from(mutation.agent_logs.len())
        .map_err(|_| SandboxStoreError::SequenceConflict)?;
    let next_last_seq = current
        .conversation
        .last_seq
        .checked_add(log_count)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    if current.conversation.last_seq != actual_last_seq {
        return Err(SandboxStoreError::SequenceConflict);
    }
    if current.revision != mutation.expected_agent_revision
        || next.revision != next_revision
        || mutation.holder.trim().is_empty()
        || mutation.fence == 0
        || next.conversation.last_seq != next_last_seq
        || next.validate_conversation().is_err()
        || next.updated_at != mutation.appended_at
        || stamp(&current.updated_at)? > appended
        || stamp(&current.work.ready_at)? > appended
        || immutable_agent_fields_changed(current, next)
        || current
            .work
            .validate_resolved_skills(&current.profile.content.skills)
            .is_err()
        || next
            .work
            .validate_resolved_skills(&next.profile.content.skills)
            .is_err()
        || !worktree_matches_agent(worktree, current)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn worktree_matches_agent(worktree: &Worktree, agent: &Agent) -> bool {
    worktree.revision > 0
        && worktree.id == agent.worktree_id
        && worktree.workspace_id == agent.workspace_id
        && worktree.sandbox_id == agent.sandbox_id
        && worktree.owner == agent.owner
        && worktree.agent_id.as_ref() == Some(&agent.id)
}

fn validate_work_delta(
    current: &Agent,
    mutation: &AgentWorkMutation,
    kind: PublicationKind,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.agent;
    let mut expected = current.work.clone();
    match kind {
        PublicationKind::StartupNotice => {
            if !open_intent_matches(current)
                || current.work.original_open.is_some()
                || current.conversation.conversation_id.is_some()
            {
                return Err(SandboxStoreError::Conflict);
            }
        }
        PublicationKind::WorkspaceBound => {
            if !current.has_no_runtime_effects() {
                return Err(SandboxStoreError::Conflict);
            }
        }
        PublicationKind::Intent => {
            if current.work.original_open.is_some()
                || current.work.cleanup_debt.iter().any(|debt| debt.is_open())
                || !open_intent_matches(next)
            {
                return Err(SandboxStoreError::Conflict);
            }
            let debt = next
                .work
                .cleanup_debt
                .last()
                .ok_or(SandboxStoreError::Conflict)?;
            if !debt.is_open() {
                return Err(SandboxStoreError::Conflict);
            }
            expected.cleanup_debt.push(debt.clone());
        }
        PublicationKind::Advance => {
            // The only generic eventless startup mutation pins skill selection.
            // Runtime receipt and readiness require independent proof.
            if current.work.resolved_skills.is_some()
                || next.work.resolved_skills.is_none()
                || current.work.original_open.is_some()
                || open_intent_matches(current)
            {
                return Err(SandboxStoreError::Conflict);
            }
            expected
                .resolved_skills
                .clone_from(&next.work.resolved_skills);
        }
        PublicationKind::Retry => {
            let lease = current
                .operation_lease()
                .ok_or(SandboxStoreError::Conflict)?;
            let due = stamp(&next.work.ready_at)?;
            let at = stamp(&mutation.appended_at)?;
            let due_ms = i64::try_from(due)
                .ok()
                .and_then(|due| due.checked_mul(1_000))
                .ok_or(SandboxStoreError::Conflict)?;
            if due <= at
                || (lease.op_kind == MajorOpKind::StartAgent && due_ms > lease.deadline_at_ms)
            {
                return Err(SandboxStoreError::Conflict);
            }
            expected.ready_at.clone_from(&next.work.ready_at);
            expected.attempts = expected
                .attempts
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?;
        }
        PublicationKind::StartupFailure | PublicationKind::Stop | PublicationKind::Delete => {
            if kind == PublicationKind::Delete {
                expected.cleanup_debt.clear();
            }
            expected.settle(mutation.appended_at.clone());
        }
        PublicationKind::Ready => return Err(SandboxStoreError::Conflict),
    }
    if next.work == expected {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

pub(super) fn stamp(value: &str) -> Result<u64, SandboxStoreError> {
    seconds_from_rfc3339(value).ok_or(SandboxStoreError::Conflict)
}
