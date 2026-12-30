use super::super::Agent;
use super::{TurnTimeoutAgent, TurnTimeoutAgentView};

impl TurnTimeoutAgent for Agent {
    fn timeout_agent(&self) -> TurnTimeoutAgentView<'_> {
        TurnTimeoutAgentView {
            id: &self.id,
            creation_key: &self.creation_key,
            creation_fingerprint: &self.creation_fingerprint,
            active_turn: self.conversation.active_turn,
            runtime_generation: self.conversation.runtime_generation,
            conversation_id: self.conversation.conversation_id.as_deref(),
            status: self.status,
            stop_requested: self.requested_stop_reason.is_some(),
        }
    }
}

impl Agent {
    /// Only an absent turn timeout or a validated `Terminal` or `Superseded`
    /// timeout bound to this Agent's incarnation allows purging a retired
    /// Sandbox. Open, malformed, or incarnation-mismatched timeouts fail closed.
    pub fn blocks_retired_sandbox_purge(&self) -> bool {
        let Some(timeout) = self.conversation.turn_timeout.as_ref() else {
            return false;
        };
        !(timeout.validate().is_ok()
            && timeout.binding().matches_incarnation(self)
            && !timeout.is_open())
    }
}

/// Ordinary output can close its original turn, but cannot admit or settle a
/// policy without the command/lane transaction that owns that decision.
pub fn validate_ordinary_publication(
    current: &Agent,
    mutation: &super::super::store::AgentConversationMutation,
) -> Result<(), super::super::store::SandboxStoreError> {
    use super::super::{store::SandboxStoreError, AgentLogKind};
    let external: Vec<_> = mutation
        .agent_logs
        .iter()
        .filter(|kind| {
            matches!(
                kind,
                AgentLogKind::ExternalApprovalRequested { .. }
                    | AgentLogKind::ExternalApprovalResolved { .. }
            )
        })
        .cloned()
        .collect();
    if current.conversation.turn_timeout == mutation.agent.conversation.turn_timeout {
        return if external.is_empty() {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        };
    }
    let Some(previous) = &current.conversation.turn_timeout else {
        return Err(SandboxStoreError::Conflict);
    };
    let closing = mutation.agent_logs.iter().any(|kind| match kind {
        AgentLogKind::TurnCompleted { turn_sequence }
        | AgentLogKind::TurnInterrupted { turn_sequence }
        | AgentLogKind::TurnFailed { turn_sequence, .. } => {
            *turn_sequence == previous.binding().turn_sequence
        }
        _ => false,
    });
    if closing
        && current.conversation.active_turn == Some(previous.binding().turn_sequence)
        && mutation.agent.conversation.active_turn.is_none()
        && previous.supersede(previous.revision()).ok().as_ref()
            == mutation.agent.conversation.turn_timeout.as_ref()
    {
        let next = mutation
            .agent
            .conversation
            .turn_timeout
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        if next
            .approval_events_since(previous)
            .map_err(|_| SandboxStoreError::Conflict)?
            == external
        {
            Ok(())
        } else {
            Err(SandboxStoreError::Conflict)
        }
    } else {
        Err(SandboxStoreError::Conflict)
    }
}
