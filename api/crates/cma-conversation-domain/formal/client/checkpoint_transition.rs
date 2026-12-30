use cma_conversation_domain::checkpoint::{
    checkpoint_transition_rule, finish_checkpoint_turn, CheckpointTurn, CheckpointTurnMismatch,
    MessageRole, TurnOutcome,
};

verus! {

pub fn check_checkpoint_transition(
    turn: &mut CheckpointTurn,
    sequence: u64,
    outcome: TurnOutcome,
) {
    let ghost before = *turn;
    let result = finish_checkpoint_turn(turn, sequence, outcome);
    let ghost expected = match (before.active_turn_sequence, before.active_owner_message) {
        (Some(active), true) if active == sequence => {
            let pair = match (
                outcome, before.active_gap_frames, before.latest_message_role,
                before.latest_message_nonempty, before.latest_message_sequence,
            ) {
                (TurnOutcome::Completed, 0, Some(MessageRole::Agent), true, Some(last)) =>
                    (Some(active), Some(last)),
                (TurnOutcome::Completed, 0, Some(MessageRole::Agent), true, None) =>
                    (Some(active), Some(0u64)),
                _ => (None, None),
            };
            let recorded = match (outcome, before.active_gap_frames) {
                (TurnOutcome::Completed, 0) => TurnOutcome::Completed,
                (TurnOutcome::Completed, _) => TurnOutcome::Failed,
                _ => outcome,
            };
            (Ok(()), CheckpointTurn {
                active_turn_sequence: None,
                latest_message_sequence: None,
                latest_message_role: None,
                latest_message_nonempty: false,
                active_owner_message: false,
                active_agent_message_count: 0,
                active_gap_frames: 0,
                latest_outcome: Some(recorded),
                answer_turn_sequence: pair.0,
                answer_sequence: pair.1,
                steering_expected_sequence: None,
                turn_metadata_set: false,
                steering_fence_appended_at: None,
            })
        },
        _ => (Err(CheckpointTurnMismatch), before),
    };
    assert((result, *turn) == expected); // checks checkpoint_transition_rule with check_checkpoint_transition in checkpoint_transition::terminal_transition_preserves_refusals_and_replaces_the_whole_turn
}

proof fn checkpoint_transition_boundaries() {
    let active = CheckpointTurn {
        active_turn_sequence: Some(8),
        latest_message_sequence: Some(13),
        latest_message_role: Some(MessageRole::Agent),
        latest_message_nonempty: true,
        active_owner_message: true,
        active_agent_message_count: 2,
        active_gap_frames: 0,
        latest_outcome: Some(TurnOutcome::Active),
        answer_turn_sequence: None,
        answer_sequence: None,
        steering_expected_sequence: Some(17),
        turn_metadata_set: true,
        steering_fence_appended_at: None,
    };
    let finished = CheckpointTurn {
        active_turn_sequence: None,
        latest_message_sequence: None,
        latest_message_role: None,
        latest_message_nonempty: false,
        active_owner_message: false,
        active_agent_message_count: 0,
        active_gap_frames: 0,
        latest_outcome: Some(TurnOutcome::Completed),
        answer_turn_sequence: Some(8),
        answer_sequence: Some(13),
        steering_expected_sequence: None,
        turn_metadata_set: false,
        steering_fence_appended_at: None,
    };
    let failed = CheckpointTurn {
        latest_outcome: Some(TurnOutcome::Failed),
        answer_turn_sequence: None,
        answer_sequence: None,
        ..finished
    };
    let gap = CheckpointTurn { active_gap_frames: 1, ..active };
    let missing = CheckpointTurn { active_owner_message: false, ..active };
    let mismatch = Err(CheckpointTurnMismatch);
    assert(checkpoint_transition_rule(active, 8, TurnOutcome::Completed, finished, Ok(())));
    assert(checkpoint_transition_rule(gap, 8, TurnOutcome::Completed, failed, Ok(())));
    assert(!checkpoint_transition_rule(gap, 8, TurnOutcome::Completed, finished, Ok(())));
    assert(checkpoint_transition_rule(active, 7, TurnOutcome::Completed, active, mismatch));
    assert(checkpoint_transition_rule(active, 9, TurnOutcome::Completed, active, mismatch));
    assert(checkpoint_transition_rule(missing, 8, TurnOutcome::Completed, missing, mismatch));
    assert(checkpoint_transition_rule(finished, 8, TurnOutcome::Completed, finished, mismatch));
    assert(!checkpoint_transition_rule(active, 9, TurnOutcome::Completed, failed, mismatch));
    assert(!checkpoint_transition_rule(active, 8, TurnOutcome::Completed, active, mismatch));
    assert(checkpoint_transition_rule(active, 8, TurnOutcome::Failed, failed, Ok(())));
    let interrupted = CheckpointTurn { latest_outcome: Some(TurnOutcome::Interrupted), ..failed };
    assert(checkpoint_transition_rule(gap, 8, TurnOutcome::Interrupted, interrupted, Ok(())));
    let blank = CheckpointTurn { latest_message_nonempty: false, ..active };
    let no_answer = CheckpointTurn { latest_outcome: Some(TurnOutcome::Completed), ..failed };
    assert(checkpoint_transition_rule(blank, 8, TurnOutcome::Completed, no_answer, Ok(())));
    let owner = CheckpointTurn { latest_message_role: Some(MessageRole::Owner), ..active };
    assert(checkpoint_transition_rule(owner, 8, TurnOutcome::Completed, no_answer, Ok(())));
    let absent = CheckpointTurn { latest_message_sequence: None, ..active };
    let fallback = CheckpointTurn { answer_sequence: Some(0), ..finished };
    assert(checkpoint_transition_rule(absent, 8, TurnOutcome::Completed, fallback, Ok(())));
}

}
