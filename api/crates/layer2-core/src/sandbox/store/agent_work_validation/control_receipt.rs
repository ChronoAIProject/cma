use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, SandboxEventKind, Worktree, WorktreeStatus,
};
use layer3_adapter::wire::v4::{PurgeAgentSlotResponse, StopAgentResponse};

use super::super::{AgentWorkMutation, SandboxStoreError, VersionedWorktree};
use super::{stamp, worktree_matches_agent};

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
