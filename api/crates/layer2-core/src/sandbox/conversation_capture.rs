use super::super::{Agent, AgentLogEntry, AgentLogKind, AgentStatus};

#[cfg(test)]
#[path = "conversation_capture_tests.rs"]
mod tests;

// A single valid publication can span several indexed point reads.
const MAX_OUTPUT_ADVANCE_ENTRIES: usize = crate::sandbox::store::MAX_AGENT_LOG_BATCH_SIZE;
const MAX_OUTPUT_ADVANCE_REVISIONS: u64 = 64;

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
        after == self
            || (after.revision > self.revision
                && !after.updated_at.is_empty()
                && same_incarnation_lineage(self, after)
                && after.status == self.status
                && after.conversation.last_seq == self.conversation.last_seq
                && after.conversation.active_turn == self.conversation.active_turn
                && after.validate_conversation().is_ok())
    }

    /// A transcript can render the authorized prefix from a later committed
    /// snapshot of the same conversation. Log-only appends can keep the
    /// aggregate revision unchanged.
    fn can_read_transcript_prefix(&self, current: &Agent) -> bool {
        self.has_same_output_head(current)
            || (current.conversation.last_seq > self.conversation.last_seq
                && current.revision >= self.revision
                && same_incarnation_lineage(self, current)
                && current.validate_conversation().is_ok())
    }

    /// Bounded pre-check before reading the newly committed durable log rows
    /// that explain an output capture advance.
    fn may_have_output_advance(&self, after: &Agent, turn: Option<u64>) -> bool {
        let Some(turn) = turn else {
            return false;
        };
        turn > 0
            && turn <= self.conversation.last_seq
            && self
                .conversation
                .active_turn
                .is_none_or(|active| turn <= active)
            && self.conversation.conversation_id.is_some()
            && self.conversation.runtime_generation.is_some()
            && same_incarnation_lineage(self, after)
            && matches!(
                after.revision.checked_sub(self.revision),
                Some(1..=MAX_OUTPUT_ADVANCE_REVISIONS)
            )
            && matches!(
                after
                    .conversation
                    .last_seq
                    .checked_sub(self.conversation.last_seq),
                Some(delta) if (1..=MAX_OUTPUT_ADVANCE_ENTRIES as u64).contains(&delta)
            )
    }

    /// Prove one or more ordinary commits on the same Agent incarnation using
    /// the bounded durable log interval (`self.last_seq + 1..=after.last_seq`).
    fn proves_output_advance(&self, after: &Agent, turn: u64, rows: &[AgentLogEntry]) -> bool {
        if turn == 0
            || turn > self.conversation.last_seq
            || self
                .conversation
                .active_turn
                .is_some_and(|active| turn > active)
            || self.conversation.conversation_id.is_none()
            || self.conversation.runtime_generation.is_none()
            || after.updated_at.is_empty()
            || !same_incarnation_lineage(self, after)
            || !matches!(
                after.revision.checked_sub(self.revision),
                Some(1..=MAX_OUTPUT_ADVANCE_REVISIONS)
            )
            || rows.len() > MAX_OUTPUT_ADVANCE_ENTRIES
            || self.conversation.last_seq.checked_add(rows.len() as u64)
                != Some(after.conversation.last_seq)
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
        let mut active = self.conversation.active_turn;
        let mut status = self.status;
        let mut stopped = false;
        for (index, row) in rows.iter().enumerate() {
            if row.agent_id != self.id
                || row.appended_at.is_empty()
                || row.seq != self.conversation.last_seq + index as u64 + 1
            {
                return false;
            }
            match &row.kind {
                AgentLogKind::Created { .. }
                | AgentLogKind::ConversationOpened { .. }
                | AgentLogKind::RuntimeGenerationRetired { .. }
                | AgentLogKind::Deleted => return false,
                AgentLogKind::TurnStarted { turn_sequence, .. } => {
                    if dispatch_blocked
                        || stopped
                        || !status.is_live()
                        || active.is_some()
                        || *turn_sequence != row.seq
                    {
                        return false;
                    }
                    active = Some(*turn_sequence);
                }
                AgentLogKind::TurnCompleted { turn_sequence }
                | AgentLogKind::TurnFailed { turn_sequence, .. }
                | AgentLogKind::TurnInterrupted { turn_sequence } => {
                    if active != Some(*turn_sequence) {
                        return false;
                    }
                    active = None;
                }
                AgentLogKind::AgentMessageDelta { content, .. } => {
                    if dispatch_blocked
                        || stopped
                        || !status.is_live()
                        || active.is_none()
                        || content.is_empty()
                    {
                        return false;
                    }
                }
                AgentLogKind::ApprovalRequested { .. } | AgentLogKind::OwnerMessage { .. } => {
                    if dispatch_blocked || stopped || !status.is_live() || active.is_none() {
                        return false;
                    }
                }
                AgentLogKind::StatusChanged { from, to } => {
                    if stopped {
                        if *from != status || *to != AgentStatus::Stopped {
                            return false;
                        }
                        status = AgentStatus::Stopped;
                        stopped = false;
                    } else {
                        if *from != status || status.transition(*to).is_err() {
                            return false;
                        }
                        status = *to;
                    }
                }
                AgentLogKind::Stopped { .. } => {
                    if stopped || status.transition(AgentStatus::Stopped).is_err() {
                        return false;
                    }
                    stopped = true;
                }
                _ => {}
            }
        }
        let expected_status = if stopped {
            AgentStatus::Stopped
        } else {
            status
        };
        after.status == expected_status && after.conversation.active_turn == active
    }
}
