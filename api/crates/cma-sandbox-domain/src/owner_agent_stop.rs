use crate::agent::owner_stop::{interrupted_message, stopped_turn};
use crate::agent::Agent;
use crate::agent_log_records::AgentLogKind;
use crate::first_message::FirstMessageFailure;
use crate::SandboxModelError;

impl Agent {
    /// Derive the terminal event once the caller has proved the current fenced Stop acknowledgement.
    /// The command record still carries the exact delivery outcome before the Stop.
    // formal: core — Interrupt the active turn only when this Stop ends it. | agent::owner_stop::stopped_turn
    pub fn settle_owner_stop_turn(&mut self) -> Option<AgentLogKind> {
        self.owner_stopped_turn()?;
        self.conversation.interrupt_active_turn()
    }

    // formal: core — Pass the status, the requested stop, the lease and the active turn. | agent::owner_stop::stopped_turn
    fn owner_stopped_turn(&self) -> Option<u64> {
        stopped_turn(
            self.status,
            self.requested_stop_reason.as_ref(),
            self.operation_lease().map(|lease| lease.op_kind),
            self.conversation.active_turn,
        )
    }

    /// Settle the first-message record only when it belongs to the closed turn.
    // formal: no decision — Pass the closed turn.
    pub fn settle_interrupted_first_message(
        &mut self,
        turn_sequence: u64,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        self.settle_first_message_of(Some(turn_sequence), at)
    }

    // formal: core — Fail the open first message of the ended turn and report its new state. | agent::owner_stop::interrupted_message
    fn settle_first_message_of(
        &mut self,
        ended: Option<u64>,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        let Some(first) = self
            .conversation
            .first_message
            .as_mut()
            .filter(|first| interrupted_message(first.state, first.turn_sequence, ended))
        else {
            return Ok(None);
        };
        first.fail(FirstMessageFailure::new(
            "owner_stopped",
            "the owner stopped the Agent before the first message completed",
            false,
            at,
        )?)?;
        Ok(Some(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        }))
    }

    /// Derive the exact output for the protected owner Stop publication.
    // formal: no decision — Name the ended turn, interrupt it, settle its first message and list both events in this order.
    pub fn settle_owner_stop(&mut self, at: &str) -> Result<Vec<AgentLogKind>, SandboxModelError> {
        let ended = self.owner_stopped_turn();
        let interruption = self.settle_owner_stop_turn();
        let first = self.settle_first_message_of(ended, at)?;
        Ok(interruption.into_iter().chain(first).collect())
    }
}
