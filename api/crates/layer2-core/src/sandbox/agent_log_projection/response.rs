//! Response parity facts shared by streaming bootstrap and publication.
use super::*;

impl AgentLogProjectionState {
    pub(super) fn observe_response(
        &mut self,
        entry: &AgentLogEntry,
        changes: &mut Vec<AgentLogEvidenceChange>,
    ) {
        let previous = self.pending_prewrite_failure.take();
        if matches!(
            entry.kind,
            AgentLogKind::OperationDeliveryChanged {
                operation: AgentOperationKind::UpdateSettings,
                ..
            }
        ) {
            self.settings_changed = true;
        }
        let turn = match select_response_turn(
            self.active.as_ref().map(|turn| turn.turn_sequence),
            self.latest_completed
                .as_ref()
                .map(|turn| turn.turn_sequence),
            self.latest_turn,
        ) {
            ResponseTurn::Active => self.active.as_mut(),
            ResponseTurn::Completed => self.latest_completed.as_mut(),
            ResponseTurn::None => None,
        };
        let Some(turn) = turn else {
            return;
        };
        let event = match &entry.kind {
            AgentLogKind::ApprovalRequested { .. } | AgentLogKind::ApprovalResolved { .. } => {
                ResponseEvidenceEvent::Approval
            }
            AgentLogKind::Usage {
                input_tokens,
                output_tokens,
                ..
            } => ResponseEvidenceEvent::Usage {
                input: *input_tokens,
                output: *output_tokens,
            },
            AgentLogKind::UsageUpdated {
                turn_sequence,
                turn_input_tokens,
                turn_output_tokens,
                ..
            } => ResponseEvidenceEvent::TurnUsage {
                turn: *turn_sequence,
                input: *turn_input_tokens,
                output: *turn_output_tokens,
            },
            AgentLogKind::OperationDeliveryChanged {
                operation_sequence,
                operation: AgentOperationKind::SendMessage,
                state: AgentOperationDelivery::PreWriteFailed,
            } => ResponseEvidenceEvent::PrewriteFailure(*operation_sequence),
            AgentLogKind::TurnFailed { turn_sequence, .. } => {
                ResponseEvidenceEvent::TurnFailed(*turn_sequence)
            }
            _ => ResponseEvidenceEvent::Other,
        };
        let effect = plan_response_evidence(
            turn.turn_sequence,
            turn.end_sequence,
            event,
            entry.seq,
            &entry.appended_at,
            previous
                .as_ref()
                .map(|(operation, source, stamp)| PrewriteEvidence {
                    operation: *operation,
                    source: *source,
                    stamp,
                }),
        );
        match effect {
            ResponseEvidenceEffect::Approval { sequence } => {
                turn.approval_change_sequence = Some(sequence);
                changes.push(AgentLogEvidenceChange::Turn(Box::new(turn.clone())));
            }
            ResponseEvidenceEffect::Usage {
                turn: selected,
                sequence,
                input,
                output,
            } => {
                turn.response_usage = Some(AgentTurnUsage {
                    turn_sequence: selected,
                    input_tokens: input,
                    output_tokens: output,
                });
                turn.response_usage_sequence = Some(sequence);
                changes.push(AgentLogEvidenceChange::Turn(Box::new(turn.clone())));
            }
            ResponseEvidenceEffect::RememberPrewrite(record) => {
                self.pending_prewrite_failure =
                    Some((record.operation, record.source, record.stamp.to_owned()));
            }
            ResponseEvidenceEffect::AttachPrewrite(position) => {
                turn.prewrite_failure_sequence = position;
            }
            ResponseEvidenceEffect::Unchanged => {}
        }
    }
}
