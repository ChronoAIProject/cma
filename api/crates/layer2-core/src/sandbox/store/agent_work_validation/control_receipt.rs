use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    Agent, AgentLogKind, AgentStatus, AgentStopReason, SandboxEventKind, Worktree, WorktreeStatus,
};
use cma_operation_runner::fenced_timeout::{
    delete_agent_rules::terminal::{DeleteWorktreePublication, delete_worktree_publication},
    delete_settlement_rules::{
        DeleteMemoryCustody, DeleteMemoryLineage, DeleteMemoryReceipt, DeleteMemoryRefusal,
        delete_memory_custody, delete_memory_projection, delete_memory_receipt,
        delete_memory_sequence,
    },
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
        let effect = lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("stop_agent");
        if !cma_operation_runner::fenced_timeout::stop_settlement_rules::stop_slot(
            current.id.as_str(),
            effect.as_str(),
            lease.op_fence,
            response.receipt.slot.as_str(),
            &response.receipt.rt_op_id,
            response.authority_fence,
            response.receipt.live_processes,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        use cma_operation_runner::fenced_timeout::stop_settlement_rules::{
            memory_stop_step, MemoryStop, MemoryStopStep, StopWorktree,
        };
        let reason = current.requested_stop_reason.clone();
        let mut facts = MemoryStop {
            owner: reason
                .as_ref()
                .map(|reason| *reason == AgentStopReason::Owner),
            owner_settled: false,
            idle: None,
            stopped: false,
            worktree: match worktree.status {
                WorktreeStatus::Creating => StopWorktree::Creating,
                WorktreeStatus::Ready | WorktreeStatus::Failed => StopWorktree::ReadyOrFailed,
                _ => StopWorktree::Other,
            },
            worktree_failed: false,
        };
        let mut next = current.clone();
        let mut logs = Vec::new();
        let mut tree = None;
        loop {
            match memory_stop_step(&facts) {
                MemoryStopStep::SettleOwner => {
                    logs = next
                        .settle_owner_stop(&self.appended_at)
                        .map_err(|_| SandboxStoreError::Conflict)?;
                    facts.owner_settled = true;
                }
                MemoryStopStep::CheckIdle => {
                    facts.idle = Some(next.conversation.active_turn.is_none())
                }
                MemoryStopStep::StopAgent => {
                    next.work.settle(self.appended_at.clone());
                    next.transition(
                        AgentStatus::Stopped,
                        self.appended_at.clone(),
                        reason.clone(),
                    )
                    .map_err(|_| SandboxStoreError::Conflict)?;
                    facts.stopped = true;
                }
                MemoryStopStep::FailWorktree => {
                    let mut failed = worktree.clone();
                    failed
                        .transition(WorktreeStatus::Failed)
                        .map_err(|_| SandboxStoreError::Conflict)?;
                    tree = Some(VersionedWorktree {
                        expected_revision: worktree.revision,
                        worktree: failed,
                    });
                    facts.worktree_failed = true;
                }
                MemoryStopStep::CheckProjection => break,
                MemoryStopStep::Conflict => return Err(SandboxStoreError::Conflict),
            }
        }
        let reason = reason.ok_or(SandboxStoreError::Conflict)?;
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
        let lease = delete_memory_custody(DeleteMemoryCustody {
            recorded_seq: current.conversation.last_seq,
            actual_seq: actual_last_seq,
            appended: stamp(&self.appended_at).ok(),
            updated: stamp(&current.updated_at).ok(),
            status: current.status,
            revision: current.revision,
            expected_revision: self.expected_agent_revision,
            fence: self.fence,
            recorded_fence: current.operation_fence(),
            holder: &self.holder,
            expected: DeleteMemoryLineage {
                agent: Some(current.id.as_str()),
                worktree: current.worktree_id.as_str(),
                workspace: current.workspace_id.as_str(),
                sandbox: current.sandbox_id.as_str(),
                owner: current.owner.as_str(),
            },
            worktree: DeleteMemoryLineage {
                agent: worktree.agent_id.as_ref().map(|agent| agent.as_str()),
                worktree: worktree.id.as_str(),
                workspace: worktree.workspace_id.as_str(),
                sandbox: worktree.sandbox_id.as_str(),
                owner: worktree.owner.as_str(),
            },
            worktree_revision: worktree.revision,
            lease: current.operation_lease(),
        })
        .map_err(|refusal| match refusal {
            DeleteMemoryRefusal::Sequence => SandboxStoreError::SequenceConflict,
            DeleteMemoryRefusal::Conflict => SandboxStoreError::Conflict,
        })?;
        let original_operation = lease
            .effect_keys(current.id.as_str())
            .supervisor_operation_key("purge_agent_slot");
        if !delete_memory_receipt(
            DeleteMemoryReceipt {
                authority_fence: response.authority_fence,
                slot: response.receipt.slot.as_str(),
                operation: &response.receipt.rt_op_id,
                active_turn: current.conversation.active_turn,
            },
            lease.op_fence,
            current.id.as_str(),
            original_operation.as_str(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = current.clone();
        next.work.cleanup_debt.clear();
        next.work.settle(self.appended_at.clone());
        next.transition(AgentStatus::Deleted, self.appended_at.clone(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let tree = match delete_worktree_publication(worktree.status, worktree.revision) {
            DeleteWorktreePublication::AlreadyRemoved => None,
            DeleteWorktreePublication::RevisionExhausted => {
                return Err(SandboxStoreError::Conflict);
            }
            DeleteWorktreePublication::Remove { revision } => {
                let mut removed = worktree.clone();
                removed.status = WorktreeStatus::Removed;
                removed.revision = revision;
                Some(VersionedWorktree {
                    expected_revision: worktree.revision,
                    worktree: removed,
                })
            }
        };
        next.conversation.last_seq = delete_memory_sequence(next.conversation.last_seq)
            .ok_or(SandboxStoreError::SequenceConflict)?;
        let event = SandboxEventKind::AgentDeleted {
            agent_id: current.id.clone(),
        };
        let logs = [AgentLogKind::Deleted];
        let projected = (
            &next,
            logs.as_slice(),
            Some(&event),
            tree.as_ref()
                .map(|row| (row.expected_revision, &row.worktree)),
        );
        let proposed = (
            &self.agent,
            self.agent_logs.as_slice(),
            self.sandbox_event.as_ref(),
            self.worktree
                .as_ref()
                .map(|row| (row.expected_revision, &row.worktree)),
        );
        if !delete_memory_projection(&proposed, &projected, PartialEq::eq, |projection| {
            projection.0.validate_conversation().is_ok()
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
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
