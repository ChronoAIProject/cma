use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, AgentCommand, CommandDispatch, CommandEvidence},
    AgentLogEntry, AgentLogKind, AgentOperationDelivery, AgentOperationKind,
};

use super::{EvidenceError, Reason};

pub(super) struct Fold<'a> {
    dispatch: &'a CommandDispatch,
    operation: AgentOperationKind,
    message_origin: Option<String>,
    evidence: CommandEvidence,
    contradiction: Option<u64>,
    unusable: bool,
}

impl<'a> Fold<'a> {
    pub(super) fn new(
        command: &AdmittedAgentCommand,
        dispatch: &'a CommandDispatch,
        bounded: bool,
    ) -> Result<Self, EvidenceError> {
        let envelope = &command.receipt.envelope;
        Ok(Self {
            dispatch,
            operation: envelope.command.kind(),
            message_origin: matches!(envelope.command, AgentCommand::Message { .. })
                .then(|| format!("command:{}", envelope.command_id)),
            evidence: if bounded {
                CommandEvidence::from_trusted_message_prefix(command)?
            } else {
                CommandEvidence::new(command)?
            },
            contradiction: None,
            unusable: false,
        })
    }

    /// Both readers finish validating the sequence interval before using the
    /// result. Only an intrinsically contradictory point supports a row fence.
    pub(super) fn observe(&mut self, entry: &AgentLogEntry) {
        if self.contradiction.is_some() {
            return;
        }
        let wrong_dispatch = entry.seq == self.dispatch.operation_sequence
            && (entry.appended_at != self.dispatch.fenced_at
                || entry.kind
                    != (AgentLogKind::OperationDeliveryChanged {
                        operation_sequence: entry.seq,
                        operation: self.operation,
                        state: AgentOperationDelivery::DispatchFenced,
                    }));
        let wrong_turn = entry.seq == self.dispatch.turn_sequence
            && self.message_origin.as_ref().is_some_and(|origin| {
                !matches!(&entry.kind,
                    AgentLogKind::TurnStarted { turn_sequence, origin_key, .. }
                    if *turn_sequence == entry.seq && origin_key.as_ref() == Some(origin))
            });
        if wrong_dispatch || wrong_turn {
            self.contradiction = Some(entry.seq);
        } else if !self.unusable {
            self.unusable = self.evidence.observe(entry).is_err();
        }
    }

    pub(super) fn finish(self) -> Result<CommandEvidence, EvidenceError> {
        if let Some(sequence) = self.contradiction {
            Err(EvidenceError::LegacyContradiction(sequence))
        } else if self.unusable {
            Err(EvidenceError::Block(Reason::EvidenceRead))
        } else {
            Ok(self.evidence)
        }
    }
}
