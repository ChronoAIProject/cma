verus! {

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
        result == Ok(()) && after == (CheckpointTurn {
            active_turn_sequence: None,
            latest_message_sequence: None,
            latest_message_role: None,
            latest_message_nonempty: false,
            active_owner_message: false,
            active_agent_message_count: 0,
            active_gap_frames: 0,
            latest_outcome: Some(recorded),
            answer_turn_sequence: if answer { Some(sequence) } else { None },
            answer_sequence: if answer { Some(message_sequence) } else { None },
            steering_expected_sequence: None,
            turn_metadata_set: false,
            steering_fence_appended_at: None,
        })
    }
}

}
