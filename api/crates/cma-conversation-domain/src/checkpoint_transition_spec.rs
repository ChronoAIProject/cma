verus! {

pub open spec fn active_turn_evidence_cleared(turn: CheckpointTurn) -> bool {
    &&& turn.active_turn_sequence.is_none()
    &&& turn.latest_message_sequence.is_none() && turn.latest_message_role.is_none()
    &&& !turn.latest_message_nonempty && !turn.active_owner_message
    &&& turn.active_agent_message_count == 0 && turn.active_gap_frames == 0
    &&& turn.steering_expected_sequence.is_none() && turn.steering_fence_appended_at.is_none()
    &&& !turn.turn_metadata_set
}

pub open spec fn checkpoint_transition_rule(
    before: CheckpointTurn,
    sequence: u64,
    outcome: TurnOutcome,
    after: CheckpointTurn,
    result: Result<(), CheckpointTurnMismatch>,
) -> bool {
    if before.active_turn_sequence != Some(sequence) || !before.active_owner_message {
        result == Err(CheckpointTurnMismatch) && after == before
    } else {
        let recorded = if outcome == TurnOutcome::Completed && before.active_gap_frames > 0 {
            TurnOutcome::Failed
        } else {
            outcome
        };
        let answer = recorded == TurnOutcome::Completed
            && before.latest_message_role == Some(MessageRole::Agent)
            && before.latest_message_nonempty;
        let message_sequence = match before.latest_message_sequence {
            Some(value) => value,
            None => 0u64,
        };
        &&& result == Ok(())
        &&& after.latest_outcome == Some(recorded)
        &&& (after.answer_turn_sequence, after.answer_sequence) ==
            if answer { (Some(sequence), Some(message_sequence)) } else { (None, None) }
        &&& active_turn_evidence_cleared(after)
    }
}

}
