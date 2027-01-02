use super::super::{
    AgentLogKind, AgentStopReason, FirstMessageDelivery, FirstMessageFailure, FirstMessageRecord,
    SandboxModelError,
};
use super::Agent;

impl Agent {
    /// Derive the terminal event once the caller has proved the current fenced Stop acknowledgement.
    /// The command record still carries the exact delivery outcome before the Stop.
    // formal: core — Select the captured owner Stop turn before recording its interruption. | fenced_timeout::control_helper_rules::owner_turn
    pub fn settle_owner_stop_turn(&mut self) -> Option<AgentLogKind> {
        use cma_operation_runner::fenced_timeout::{
            control_helper_rules::owner_turn, stop_settlement_rules::StopReason,
        };
        let reason = self
            .requested_stop_reason
            .as_ref()
            .map(|reason| match reason {
                AgentStopReason::Owner => StopReason::Owner,
                AgentStopReason::BindingRetired => StopReason::BindingRetired,
                _ => StopReason::Other,
            });
        owner_turn(
            self.status,
            reason,
            self.operation_lease().map(|lease| lease.op_kind),
            self.conversation.active_turn,
        )?;
        self.conversation.interrupt_active_turn()
    }

    /// Settle the first message when Restart admission proves its closed turn.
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
        Self::record_interrupted_first_message(first, at).map(Some)
    }

    // formal: core — Select the first message by its stored delivery state and captured turn. | fenced_timeout::control_helper_rules::interrupted_first_message
    fn settle_claimed_interrupted_first_message(
        &mut self,
        turn_sequence: u64,
        at: &str,
    ) -> Result<Option<AgentLogKind>, SandboxModelError> {
        use cma_operation_runner::fenced_timeout::control_helper_rules::interrupted_first_message;
        let Some(first) = self.conversation.first_message.as_mut().filter(|first| {
            use cma_sandbox_domain::first_message_shape::FirstMessageDelivery as Delivery;
            let state = match first.state {
                FirstMessageDelivery::Queued => Delivery::Queued,
                FirstMessageDelivery::DispatchFenced => Delivery::DispatchFenced,
                FirstMessageDelivery::WriteConfirmed => Delivery::WriteConfirmed,
                FirstMessageDelivery::ExecutionObserved => Delivery::ExecutionObserved,
                FirstMessageDelivery::Completed => Delivery::Completed,
                FirstMessageDelivery::Failed => Delivery::Failed,
                FirstMessageDelivery::RecoveryRequired => Delivery::RecoveryRequired,
            };
            interrupted_first_message(state, first.turn_sequence, turn_sequence)
        }) else {
            return Ok(None);
        };
        Self::record_interrupted_first_message(first, at).map(Some)
    }

    fn record_interrupted_first_message(
        first: &mut FirstMessageRecord,
        at: &str,
    ) -> Result<AgentLogKind, SandboxModelError> {
        first.fail(FirstMessageFailure::new(
            "owner_stopped",
            "the owner stopped the Agent before the first message completed",
            false,
            at,
        )?)?;
        Ok(AgentLogKind::FirstMessageChanged {
            state: first.state,
            recovery_generation: first.recovery_generation,
        })
    }

    /// Derive the exact output for the protected owner Stop publication.
    // formal: core — Plan the exact owner Stop logs around the captured turn and first-message mutations. | fenced_timeout::control_helper_rules::owner_stop_logs
    pub fn settle_owner_stop(&mut self, at: &str) -> Result<Vec<AgentLogKind>, SandboxModelError> {
        use cma_operation_runner::fenced_timeout::control_helper_rules::{
            owner_stop_logs, OwnerStopLogs,
        };
        let mut interruption = self.settle_owner_stop_turn().and_then(|log| match log {
            AgentLogKind::TurnInterrupted { turn_sequence } => Some((turn_sequence, log)),
            _ => None,
        });
        let mut first = None;
        loop {
            match owner_stop_logs(interruption.take(), first.take()) {
                OwnerStopLogs::Empty => return Ok(Vec::new()),
                OwnerStopLogs::SettleFirst { turn, interrupted } => {
                    first = Some(self.settle_claimed_interrupted_first_message(turn, at)?);
                    interruption = Some((turn, interrupted));
                }
                OwnerStopLogs::Publish {
                    interruption,
                    following_message,
                } => {
                    return Ok(std::iter::once(interruption)
                        .chain(following_message)
                        .collect());
                }
            }
        }
    }
}
