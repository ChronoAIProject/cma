//! Domain transition for a restart after the store proves the exact owner Stop.
use crate::agent::restart::{
    next_sequence, open_message_turn, owner_restart, require_closed_turn, require_open_turn,
    StoppedAgent,
};
use crate::agent::Agent;
use crate::agent_log_records::AgentLogKind;
use crate::status::AgentStatus;
use crate::worktree::Worktree;
use crate::SandboxModelError;
use cma_types::seconds_from_rfc3339;

impl Agent {
    /// Reserve the live slot and schedule reopening the retained conversation.
    /// The control store must commit this alongside predecessor and admission
    /// evidence. Only the worker can verify attachment and publish Ready.
    // formal: core — Refuse an open turn, then plan the restart. | agent::restart::require_closed_turn
    pub fn admit_owner_restart(
        &self,
        worktree: &Worktree,
        at: String,
    ) -> Result<Self, SandboxModelError> {
        require_closed_turn(self.conversation.active_turn)?;
        self.plan_owner_restart(worktree, at)
            .map(|(agent, _)| agent)
    }

    /// The caller must verify terminal evidence for this exact first-message turn.
    // formal: core — Pass the stop, the first message with its turn and the state of the log. | agent::restart::open_message_turn
    pub fn owner_restart_first_message_turn(&self) -> Option<u64> {
        let first = self.conversation.first_message.as_ref();
        open_message_turn(
            self.status,
            self.stop_reason.as_ref(),
            first.map(|first| first.state),
            first.and_then(|first| first.turn_sequence),
            self.conversation.last_seq,
            self.conversation.active_turn,
        )
    }

    /// Check the retained Agent and Worktree state before proving Runtime closure.
    // formal: no decision — Settle the open first message in a copy, then plan the restart of the copy.
    pub fn validate_owner_restart_preflight(
        &self,
        worktree: &Worktree,
        at: String,
    ) -> Result<(), SandboxModelError> {
        let settled = self.with_settled_first_message(&at)?;
        settled.plan_owner_restart(worktree, at).map(|_| ())
    }

    // formal: core — Copy the Agent and settle the first message that the stop left open. | agent::restart::open_message_turn
    fn with_settled_first_message(&self, at: &str) -> Result<Self, SandboxModelError> {
        let mut settled = self.clone();
        if let Some(turn) = self.owner_restart_first_message_turn() {
            settled.settle_interrupted_first_message(turn, at)?;
        }
        Ok(settled)
    }

    /// Plan a restart after the store has verified the retained owner Stop and turn evidence.
    // formal: no decision — Settle the named turn in a copy, plan its restart, then count and add the row of the first message.
    pub fn plan_owner_restart_after_interruption(
        &self,
        worktree: &Worktree,
        at: String,
        turn: u64,
    ) -> Result<(Self, Vec<AgentLogKind>), SandboxModelError> {
        let (settled, first) = self.with_named_message_settled(turn, &at)?;
        let (mut next, interruption) = settled.plan_owner_restart(worktree, at)?;
        next.count_first_message_row()?;
        let mut logs: Vec<_> = interruption.into_iter().collect();
        logs.push(first);
        Ok((next, logs))
    }

    // formal: core — Copy the Agent and settle the first message of the named turn. | agent::restart::require_open_turn
    fn with_named_message_settled(
        &self,
        turn: u64,
        at: &str,
    ) -> Result<(Self, AgentLogKind), SandboxModelError> {
        require_open_turn(self.owner_restart_first_message_turn(), turn)?;
        let mut settled = self.clone();
        let first = settled
            .settle_interrupted_first_message(turn, at)?
            .ok_or_else(invalid_first_message)?;
        Ok((settled, first))
    }

    // formal: core — Give the row of the first message the next number. | agent::restart::next_sequence
    fn count_first_message_row(&mut self) -> Result<(), SandboxModelError> {
        self.conversation.last_seq =
            next_sequence(self.conversation.last_seq).ok_or_else(invalid_first_message)?;
        Ok(())
    }

    /// Plan the same restart for records whose original Stop left a turn open.
    /// The store must prove the exact owner Stop and native Close, then append
    /// the interruption and admit the restart together under the same fence.
    // formal: core — Check the lineage, then pass every retained part and the three times, and store the planned counters. | agent::restart::owner_restart
    pub fn plan_owner_restart(
        &self,
        worktree: &Worktree,
        at: String,
    ) -> Result<(Self, Option<AgentLogKind>), SandboxModelError> {
        self.validate_prerequisites(worktree)?;
        let conversation = &self.conversation;
        let plan = owner_restart(
            StoppedAgent {
                status: self.status,
                stop: self.stop_reason.as_ref(),
                requested_stop: self.requested_stop_reason.as_ref(),
                stopped_at: self.stopped_at.as_deref().and_then(seconds_from_rfc3339),
                updated_at: seconds_from_rfc3339(&self.updated_at),
                was_ready: self.ready_at.is_some(),
                deleted: self.deleted_at.is_some(),
                failed: self.failure.is_some(),
                queued: conversation.queued_messages.len(),
                first_message: conversation
                    .first_message
                    .as_ref()
                    .map(|message| message.state),
                operation: conversation
                    .operation
                    .as_ref()
                    .map(|operation| operation.state),
                settled: self.work.is_settled(),
                active_turn: conversation.active_turn,
                revision: self.revision,
                last_sequence: conversation.last_seq,
            },
            seconds_from_rfc3339(&at),
        )
        .ok_or_else(|| SandboxModelError::invalid_value("agent.restart"))?;
        let mut next = self.clone();
        let interruption = next.conversation.interrupt_active_turn();
        next.conversation.last_seq = plan.last_sequence;
        next.revision = plan.revision;
        next.status = AgentStatus::Restarting;
        next.stop_reason = None;
        next.stopped_at = None;
        next.updated_at = at;
        if plan.interrupted {
            next.validate_conversation()?;
        }
        Ok((next, interruption))
    }
}

// formal: no decision — Name the refused field.
fn invalid_first_message() -> SandboxModelError {
    SandboxModelError::invalid_value("agent.restart.first_message")
}
