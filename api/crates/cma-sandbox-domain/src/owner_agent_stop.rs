use crate::agent::Agent;
use crate::agent_log_records::AgentLogKind;
use crate::first_message::FirstMessageFailure;
use crate::lease::MajorOpKind;
use crate::status::AgentStatus;
use crate::store::AgentStopReason;
use crate::SandboxModelError;

impl Agent {
    /// Derive the terminal event once the caller has proved the current fenced Stop acknowledgement.
    /// The command record still carries the exact delivery outcome before the Stop.
    pub fn settle_owner_stop_turn(&mut self) -> Option<AgentLogKind> {
        if self.status != AgentStatus::Stopping
            || self.requested_stop_reason != Some(AgentStopReason::Owner)
            || self
                .operation_lease()
                .is_none_or(|lease| lease.op_kind != MajorOpKind::StopAgent)
        {
            return None;
        }
        self.conversation.interrupt_active_turn()
    }

    /// Settle the first-message record only when it belongs to the closed turn.
    pub fn settle_interrupted_first_message(
        &mut self,
        turn_sequence: u64,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        let Some(first) = self
            .conversation
            .first_message
            .as_mut()
            .filter(|first| !first.is_terminal() && first.turn_sequence == Some(turn_sequence))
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
    pub fn settle_owner_stop(&mut self, at: &str) -> Result<Vec<AgentLogKind>, SandboxModelError> {
        let Some(interrupted @ AgentLogKind::TurnInterrupted { turn_sequence }) =
            self.settle_owner_stop_turn()
        else {
            return Ok(Vec::new());
        };
        let mut logs = vec![interrupted];
        logs.extend(self.settle_interrupted_first_message(turn_sequence, at)?);
        Ok(logs)
    }
}
