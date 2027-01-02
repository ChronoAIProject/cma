//! Read-only scheduling hints. A hint never authorizes a state transition;
//! reconciliation still validates the authoritative snapshot and complete log.
use super::{AdmittedAgentCommand, AgentCommand, AgentResponseStatus};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_ownership, turn_reconcile_hint, OwnershipCheck, OwnershipStep, ReconcileHint, ReconcileHintStep,
};
use crate::sandbox::AgentStatus;
use crate::AgentId;

pub const MAX_COMMAND_RECONCILE_HEADS: usize = 50;

// formal: blocked — Use the configured delay only while the dispatched command remains nonterminal. | Layer 2 response status | turn_ownership selects terminal stop or pacing from the observed status. | sandbox::agent_io::worker::pacing_tests::dispatched_rechecks_stop_at_terminal_and_use_only_the_injected_delay
pub(super) fn recheck_delay(
    status: AgentResponseStatus,
    configured: std::time::Duration,
) -> std::time::Duration {
    let readback = OwnershipCheck::Readback { missing: false, terminal: status.is_terminal() };
    if turn_ownership(readback) == OwnershipStep::Stop {
        std::time::Duration::ZERO
    } else {
        configured
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandReconcileHead {
    pub agent_id: AgentId,
    pub sandbox_id: Option<crate::SandboxId>,
    pub last_seq: u64,
    pub status: AgentStatus,
    pub working_without_approval: bool,
    pub runtime_generation: Option<u64>,
    pub active_turn: Option<u64>,
}

impl AdmittedAgentCommand {
    // A running message can accumulate text and tool events without any
    // ledger transition. These hints never replace the authoritative fold.
    // formal: blocked — Check for progress on the same live executing append. | Layer 2 command and runtime head | turn_reconcile_hint compares the exact dispatch and cursor. | sandbox::agent_operation_tests::command_evidence_tests::reconcile_pacing::only_executing_messages_can_coalesce_progress_before_the_next_fold
    pub(in crate::sandbox) fn streaming_progress(&self, head: &CommandReconcileHead) -> bool {
        turn_reconcile_hint(self.reconcile_hint(head)) == ReconcileHintStep::Streaming
    }

    // formal: blocked — Check the exact head before deferring a full evidence fold. | Layer 2 command and runtime head | turn_reconcile_hint requires the current cursor and the matching dispatch. | sandbox::agent_operation_tests::command_evidence_tests::reconcile_pacing::current_predicate_requires_every_reconciliation_invariant
    pub fn reconciliation_current(&self, head: &CommandReconcileHead) -> bool {
        turn_reconcile_hint(self.reconcile_hint(head)) == ReconcileHintStep::Current
    }

    // formal: no decision — Borrow the dispatch, observation and runtime head when both records exist.
    fn reconcile_hint<'a>(&'a self, head: &'a CommandReconcileHead) -> Option<ReconcileHint<'a>> {
        let dispatch = self.work.dispatch.as_ref()?;
        let observation = self.work.observation.as_ref()?;
        Some(ReconcileHint {
            agent: head.agent_id.as_str(),
            dispatch_agent: dispatch.claim.agent_id.as_str(),
            live: head.status.is_live(),
            working: head.working_without_approval,
            generation: head.runtime_generation,
            dispatched_generation: dispatch.runtime_generation,
            active_turn: head.active_turn,
            dispatched_turn: dispatch.turn_sequence,
            cursor: observation.event_cursor,
            head: head.last_seq,
            delivery: super::ledger_delivery(observation.delivery),
            terminal: self.status.is_terminal(),
            in_progress: self.status == AgentResponseStatus::InProgress,
            failure: self.work.failure.is_some(),
            leased: self.work.lease.is_some(),
            message: matches!(self.receipt.envelope.command, AgentCommand::Message { .. }),
            ordinary_append: self.receipt.envelope.is_ordinary_append(),
        })
    }
}
