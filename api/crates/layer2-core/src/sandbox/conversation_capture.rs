use super::super::{Agent, AgentLogEntry, AgentLogKind};
use cma_conversation_domain::{
    capture_advance::{
        may_advance_output, open_captured_batch, reads_transcript_prefix, same_output_head,
        CaptureBinding, CaptureLineage, CapturedBatch,
    },
    capture_replay::{
        matches_captured_head, replay_capture_event, CaptureHead, CaptureReplayEvent,
        CaptureReplayState,
    },
    capture_window::captured_row_matches,
};

#[cfg(test)]
#[path = "conversation_capture_tests.rs"]
mod tests;

// A single valid publication can span several indexed point reads.
const MAX_OUTPUT_ADVANCE_ENTRIES: usize = crate::sandbox::store::MAX_AGENT_LOG_BATCH_SIZE;

/// Compare every field that binds an Agent record to one incarnation.
fn capture_lineage(before: &Agent, after: &Agent) -> CaptureLineage {
    CaptureLineage {
        agent: after.id == before.id,
        owner: after.owner == before.owner,
        sandbox: after.sandbox_id == before.sandbox_id,
        workspace: after.workspace_id == before.workspace_id,
        worktree: after.worktree_id == before.worktree_id,
        creation_key: after.creation_key == before.creation_key,
        creation_fingerprint: after.creation_fingerprint == before.creation_fingerprint,
        created_at: after.created_at == before.created_at,
        creation_worktree: after.creation_worktree_id() == before.creation_worktree_id(),
        origin: after.origin == before.origin,
        capabilities: after.capabilities == before.capabilities,
        profile: after.profile == before.profile,
        deletion: after.deleted_at == before.deleted_at,
        conversation: after.conversation.conversation_id == before.conversation.conversation_id,
        generation: after.conversation.runtime_generation == before.conversation.runtime_generation,
    }
}

fn capture_binding(agent: &Agent) -> CaptureBinding {
    CaptureBinding {
        conversation: agent.conversation.conversation_id.is_some(),
        generation: agent.conversation.runtime_generation.is_some(),
    }
}

fn capture_head(agent: &Agent) -> CaptureHead {
    CaptureHead {
        revision: agent.revision,
        last_seq: agent.conversation.last_seq,
        active_turn: agent.conversation.active_turn,
        status: agent.status,
    }
}

/// Keep only the turn, status or text that decides how one row changes the head.
fn capture_event(kind: &AgentLogKind) -> CaptureReplayEvent<'_> {
    match kind {
        AgentLogKind::Created { .. }
        | AgentLogKind::ConversationOpened { .. }
        | AgentLogKind::RuntimeGenerationRetired { .. }
        | AgentLogKind::Deleted => CaptureReplayEvent::IncarnationBoundary,
        AgentLogKind::TurnStarted { turn_sequence, .. } => {
            CaptureReplayEvent::Start(*turn_sequence)
        }
        AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. }
        | AgentLogKind::TurnInterrupted { turn_sequence } => {
            CaptureReplayEvent::End(*turn_sequence)
        }
        AgentLogKind::AgentMessageDelta { content, .. } => CaptureReplayEvent::Text(content),
        AgentLogKind::ApprovalRequested { .. } | AgentLogKind::OwnerMessage { .. } => {
            CaptureReplayEvent::ActiveTurnOnly
        }
        AgentLogKind::StatusChanged { from, to } => CaptureReplayEvent::Status(*from, *to),
        AgentLogKind::Stopped { .. } => CaptureReplayEvent::Stop,
        _ => CaptureReplayEvent::Unchanged,
    }
}

pub trait AgentOutputCapture {
    fn has_same_output_head(&self, after: &Agent) -> bool;
    fn can_read_transcript_prefix(&self, current: &Agent) -> bool;
    fn may_have_output_advance(&self, after: &Agent, turn: Option<u64>) -> bool;
    fn proves_output_advance(&self, after: &Agent, turn: u64, rows: &[AgentLogEntry]) -> bool;
}

impl AgentOutputCapture for Agent {
    /// Accept monotonic non-log revisions (for example title, work-state,
    /// task-receipt, or stop-intent updates) on the exact same incarnation,
    /// lineage, status, and output head.
    fn has_same_output_head(&self, after: &Agent) -> bool {
        same_output_head(
            after == self,
            capture_head(self),
            capture_head(after),
            &after.updated_at,
            capture_lineage(self, after),
            || after.validate_conversation().is_ok(),
        )
    }

    /// A transcript can render the authorized prefix from a later committed
    /// snapshot of the same conversation. Log-only appends can keep the
    /// aggregate revision unchanged.
    fn can_read_transcript_prefix(&self, current: &Agent) -> bool {
        reads_transcript_prefix(
            self.has_same_output_head(current),
            capture_head(self),
            capture_head(current),
            capture_lineage(self, current),
            || current.validate_conversation().is_ok(),
        )
    }

    /// Bounded pre-check before reading the newly committed durable log rows
    /// that explain an output capture advance.
    fn may_have_output_advance(&self, after: &Agent, turn: Option<u64>) -> bool {
        may_advance_output(
            turn,
            capture_head(self),
            capture_head(after),
            capture_binding(self),
            capture_lineage(self, after),
            MAX_OUTPUT_ADVANCE_ENTRIES as u64,
        )
    }

    /// Prove one or more ordinary commits on the same Agent incarnation using
    /// the bounded durable log interval (`self.last_seq + 1..=after.last_seq`).
    fn proves_output_advance(&self, after: &Agent, turn: u64, rows: &[AgentLogEntry]) -> bool {
        match open_captured_batch(
            turn,
            capture_head(self),
            capture_head(after),
            &after.updated_at,
            capture_binding(self),
            capture_lineage(self, after),
            rows.len() as u64,
            MAX_OUTPUT_ADVANCE_ENTRIES as u64,
            || after.validate_conversation().is_ok(),
        ) {
            CapturedBatch::Refused => return false,
            CapturedBatch::SameHead => return self.has_same_output_head(after),
            CapturedBatch::Replay => {}
        }
        let dispatch_blocked = self
            .conversation
            .turn_timeout
            .as_ref()
            .is_some_and(|timeout| timeout.blocks_dispatch());
        let mut state = CaptureReplayState {
            status: self.status,
            active_turn: self.conversation.active_turn,
            pending_stop: false,
        };
        for (index, row) in rows.iter().enumerate() {
            if !captured_row_matches(
                self.id.as_str(),
                row.agent_id.as_str(),
                self.conversation.last_seq,
                index as u64,
                row.seq,
                &row.appended_at,
            ) {
                return false;
            }
            let Some(next) =
                replay_capture_event(state, dispatch_blocked, row.seq, capture_event(&row.kind))
            else {
                return false;
            };
            state = next;
        }
        matches_captured_head(state, after.status, after.conversation.active_turn)
    }
}
