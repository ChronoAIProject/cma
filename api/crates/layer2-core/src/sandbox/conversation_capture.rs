use super::super::{Agent, AgentLogEntry, AgentLogKind, AgentStatus};
use cma_conversation_domain::capture_replay::{
    keeps_output_head, keeps_transcript_prefix, matches_captured_head, replay_capture_step,
    CaptureEvent, CaptureReplay, CapturedHead,
};
use cma_conversation_domain::capture_window::{
    captured_row_matches, permits_capture_window, permits_captured_batch, permits_captured_turn,
};

#[cfg(test)]
#[path = "conversation_capture_tests.rs"]
mod tests;

// A single valid publication can span several indexed point reads.
const MAX_OUTPUT_ADVANCE_ENTRIES: u64 = crate::sandbox::store::MAX_AGENT_LOG_BATCH_SIZE as u64;

fn same_incarnation_lineage(before: &Agent, after: &Agent) -> bool {
    after.id == before.id
        && after.owner == before.owner
        && after.sandbox_id == before.sandbox_id
        && after.workspace_id == before.workspace_id
        && after.worktree_id == before.worktree_id
        && after.creation_key == before.creation_key
        && after.creation_fingerprint == before.creation_fingerprint
        && after.created_at == before.created_at
        && after.creation_worktree_id() == before.creation_worktree_id()
        && after.origin == before.origin
        && after.capabilities == before.capabilities
        && after.profile == before.profile
        && after.deleted_at == before.deleted_at
        && after.conversation.conversation_id == before.conversation.conversation_id
        && after.conversation.runtime_generation == before.conversation.runtime_generation
}

fn captured_head(agent: &Agent) -> CapturedHead {
    CapturedHead {
        revision: agent.revision,
        last_seq: agent.conversation.last_seq,
        active_turn: agent.conversation.active_turn,
    }
}

fn capture_event(status: AgentStatus, kind: &AgentLogKind) -> CaptureEvent {
    match kind {
        AgentLogKind::Created { .. }
        | AgentLogKind::ConversationOpened { .. }
        | AgentLogKind::RuntimeGenerationRetired { .. }
        | AgentLogKind::Deleted => CaptureEvent::IncarnationBoundary,
        AgentLogKind::TurnStarted { turn_sequence, .. } => CaptureEvent::Start(*turn_sequence),
        AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. }
        | AgentLogKind::TurnInterrupted { turn_sequence } => CaptureEvent::End(*turn_sequence),
        AgentLogKind::AgentMessageDelta { content, .. } => CaptureEvent::Text {
            empty: content.is_empty(),
        },
        AgentLogKind::ApprovalRequested { .. } | AgentLogKind::OwnerMessage { .. } => {
            CaptureEvent::ActiveTurnOnly
        }
        AgentLogKind::StatusChanged { from, to } => CaptureEvent::Status {
            from_current: *from == status,
            to_stopped: *to == AgentStatus::Stopped,
            allowed: status.transition(*to).is_ok(),
        },
        AgentLogKind::Stopped { .. } => CaptureEvent::Stop {
            allowed: status.transition(AgentStatus::Stopped).is_ok(),
        },
        _ => CaptureEvent::Unchanged,
    }
}

impl Agent {
    /// Accept monotonic non-log revisions (for example title, work-state,
    /// task-receipt, or stop-intent updates) on the exact same incarnation,
    /// lineage, status, and output head.
    pub fn has_same_output_head(&self, after: &Agent) -> bool {
        after == self
            || (keeps_output_head(
                captured_head(self),
                captured_head(after),
                after.status == self.status,
            ) && !after.updated_at.is_empty()
                && same_incarnation_lineage(self, after)
                && after.validate_conversation().is_ok())
    }

    /// A transcript can render the authorized prefix from a later committed
    /// snapshot of the same conversation. Log-only appends can keep the
    /// aggregate revision unchanged.
    pub fn can_read_transcript_prefix(&self, current: &Agent) -> bool {
        self.has_same_output_head(current)
            || (keeps_transcript_prefix(captured_head(self), captured_head(current))
                && same_incarnation_lineage(self, current)
                && current.validate_conversation().is_ok())
    }

    /// Bounded pre-check before reading the newly committed durable log rows
    /// that explain an output capture advance.
    pub fn may_have_output_advance(&self, after: &Agent, turn: Option<u64>) -> bool {
        let Some(turn) = turn else {
            return false;
        };
        permits_captured_turn(
            turn,
            self.conversation.last_seq,
            self.conversation.active_turn,
        ) && self.conversation.conversation_id.is_some()
            && self.conversation.runtime_generation.is_some()
            && same_incarnation_lineage(self, after)
            && permits_capture_window(
                self.revision,
                after.revision,
                self.conversation.last_seq,
                after.conversation.last_seq,
                MAX_OUTPUT_ADVANCE_ENTRIES,
            )
    }

    /// Prove one or more ordinary commits on the same Agent incarnation using
    /// the bounded durable log interval (`self.last_seq + 1..=after.last_seq`).
    pub fn proves_output_advance(&self, after: &Agent, turn: u64, rows: &[AgentLogEntry]) -> bool {
        if !permits_captured_turn(
            turn,
            self.conversation.last_seq,
            self.conversation.active_turn,
        ) || self.conversation.conversation_id.is_none()
            || self.conversation.runtime_generation.is_none()
            || after.updated_at.is_empty()
            || !same_incarnation_lineage(self, after)
            || !permits_captured_batch(
                self.revision,
                after.revision,
                self.conversation.last_seq,
                after.conversation.last_seq,
                rows.len() as u64,
                MAX_OUTPUT_ADVANCE_ENTRIES,
            )
            || after.validate_conversation().is_err()
        {
            return false;
        }
        if rows.is_empty() {
            return self.has_same_output_head(after);
        }
        if !self.status.is_live() || self.status == AgentStatus::Starting {
            return false;
        }
        let dispatch_blocked = self
            .conversation
            .turn_timeout
            .as_ref()
            .is_some_and(|timeout| timeout.blocks_dispatch());
        let mut replay = CaptureReplay {
            active_turn: self.conversation.active_turn,
            pending_stop: false,
        };
        let mut status = self.status;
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
            let writable = !dispatch_blocked && status.is_live();
            let event = capture_event(status, &row.kind);
            let Some(next) = replay_capture_step(replay, writable, row.seq, event) else {
                return false;
            };
            replay = next;
            if let AgentLogKind::StatusChanged { to, .. } = &row.kind {
                status = *to;
            }
        }
        matches_captured_head(
            replay,
            after.status == status,
            after.status == AgentStatus::Stopped,
            after.conversation.active_turn,
        )
    }
}
