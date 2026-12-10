use super::super::{
    AgentLogKind, AgentStopReason, AgentWorkStep, FirstMessageFailure, SandboxModelError,
};
use super::Agent;

impl Agent {
    /// Derive the terminal event once the caller has proved the current native Close.
    /// The command record still carries the exact delivery outcome before the Stop.
    pub fn settle_owner_stop_turn(&mut self) -> Option<AgentLogKind> {
        if self.work.step != AgentWorkStep::PublishStopped
            || self.requested_stop_reason != Some(AgentStopReason::Owner)
            || !self
                .work
                .receipts
                .iter()
                .any(|receipt| receipt.step == AgentWorkStep::CloseProcess)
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
