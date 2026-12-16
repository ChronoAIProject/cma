//! Read-only scheduling hints. A hint never authorizes a state transition;
//! reconciliation still validates the authoritative snapshot and complete log.
use super::{AdmittedAgentCommand, AgentCommand, AgentResponseStatus};
use crate::sandbox::{AgentOperationDelivery, AgentStatus};
use crate::AgentId;

pub const MAX_COMMAND_RECONCILE_HEADS: usize = 50;

pub(super) fn recheck_delay(
    status: AgentResponseStatus,
    configured: std::time::Duration,
) -> std::time::Duration {
    if status.is_terminal() {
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
    // ledger transition. This is a short scheduling hint, never an idle
    // audit exemption or authority to acknowledge a later cursor.
    pub(in crate::sandbox) fn streaming_progress(&self, head: &CommandReconcileHead) -> bool {
        let (Some(dispatch), Some(observation)) = (&self.work.dispatch, &self.work.observation)
        else {
            return false;
        };
        self.receipt.envelope.is_ordinary_append()
            && self.status == AgentResponseStatus::InProgress
            && self.work.lease.is_none()
            && self.work.failure.is_none()
            && observation.delivery == AgentOperationDelivery::ExecutionObserved
            && observation.event_cursor < head.last_seq
            && head.agent_id == dispatch.claim.agent_id
            && head.status.is_live()
            && head.working_without_approval
            && head.runtime_generation == Some(dispatch.runtime_generation)
            && head.active_turn == Some(dispatch.turn_sequence)
    }

    pub fn reconciliation_current(&self, head: &CommandReconcileHead) -> bool {
        let Some(dispatch) = &self.work.dispatch else {
            return false;
        };
        let Some(observation) = &self.work.observation else {
            return false;
        };
        !self.status.is_terminal()
            && self.work.failure.is_none()
            && observation.event_cursor == head.last_seq
            && head.agent_id == dispatch.claim.agent_id
            && head.status.is_live()
            && head.runtime_generation == Some(dispatch.runtime_generation)
            && (!matches!(self.receipt.envelope.command, AgentCommand::Message { .. })
                || head.active_turn == Some(dispatch.turn_sequence))
            && (!matches!(
                observation.delivery,
                AgentOperationDelivery::WriteConfirmed | AgentOperationDelivery::ExecutionObserved
            ) || self.work.lease.is_none())
    }
}
