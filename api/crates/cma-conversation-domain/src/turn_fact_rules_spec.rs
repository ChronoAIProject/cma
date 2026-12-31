use cma_types::clock::utc_text_result;
use crate::retained_text::{retained_model_rule, retained_native_id_rule};

verus! {

pub open spec fn response_fact_positions_rule(evidence: ResponseFactPositions, valid: bool) -> bool {
    let usage_bound = match evidence.usage {
        Some(seq) => evidence.usage_turn == Some(evidence.turn) && evidence.turn < seq <= evidence.through,
        None => evidence.usage_turn is None,
    };
    let approval_bound = match evidence.approval {
        Some(seq) => evidence.turn < seq <= evidence.through
            && match evidence.terminal { Some(end) => seq < end, None => true },
        None => true,
    };
    let failure_bound = match evidence.prewrite {
        Some(seq) => evidence.failed && seq > evidence.turn && match evidence.terminal {
            Some(end) => end as int - seq as int == 1,
            None => seq == u64::MAX,
        },
        None => true,
    };
    valid == (usage_bound && approval_bound && failure_bound)
}

pub open spec fn after_turn(facts: TurnFactPositions, position: u64) -> bool {
    facts.turn < position <= facts.through
}

pub open spec fn optional_after_turn(facts: TurnFactPositions, position: Option<u64>) -> bool {
    match position { Some(sequence) => after_turn(facts, sequence), None => true }
}

pub open spec fn turn_fact_positions_rule(facts: TurnFactPositions, valid: bool) -> bool {
    let usage_is_bound = match facts.usage {
        Some(sequence) => after_turn(facts, sequence) && facts.usage_turn == Some(facts.turn),
        None => facts.usage_turn is None,
    };
    let owner_is_bound = match facts.owner {
        Some(owner) => 1 <= owner <= facts.through && owner != facts.turn,
        None => false,
    };
    let last_is_bound = match facts.last_message {
        Some((sequence, agent)) => 1 <= sequence <= facts.through
            && (agent ==> facts.turn < sequence),
        None => false,
    };
    let terminal_follows_last = match (facts.terminal, facts.last_message) {
        (Some(end), Some((last, _))) => last < end,
        _ => true,
    };
    let gap_fits = match facts.first_gap {
        Some(gap) => facts.lost_frames > 0 && after_turn(facts, gap)
            && match facts.terminal { Some(end) => gap < end, None => true },
        None => facts.lost_frames == 0,
    };
    let terminal_presence = (facts.terminal is Some) == !(facts.outcome is Active);
    valid == (1 <= facts.turn <= facts.through && facts.generation > 0 && usage_is_bound
        && (match facts.previous { Some(previous) => 1 <= previous < facts.turn, None => true })
        && owner_is_bound && optional_after_turn(facts, facts.first_assistant)
        && last_is_bound && optional_after_turn(facts, facts.metadata)
        && optional_after_turn(facts, facts.terminal) && terminal_follows_last
        && gap_fits && terminal_presence
        && (facts.source_completed ==> facts.terminal is Some)
        && (facts.outcome is Completed ==> facts.source_completed && facts.lost_frames == 0))
}

pub open spec fn final_turn_answer_rule(
    completed: bool, lost_frames: u64, last_message: Option<(u64, bool, bool)>, answer: Option<u64>,
) -> bool {
    let eligible = completed && lost_frames == 0 && match last_message {
        Some((_, agent, nonempty)) => agent && nonempty,
        None => false,
    };
    (answer is Some) == eligible
        && match (answer, last_message) {
            (Some(sequence), Some((last, _, _))) => sequence == last,
            _ => true,
        }
}

}


verus! {

pub open spec fn turn_fact_validation_rule(evidence: TurnFactEvidence, decision: TurnFactValidation) -> bool {
    let positions = evidence.positions;
    let response = ResponseFactPositions {
        turn: positions.turn,
        through: positions.through,
        usage_turn: evidence.response_usage_turn,
        usage: evidence.response_usage_sequence,
        approval: evidence.approval_change_sequence,
        prewrite: evidence.prewrite_failure_sequence,
        terminal: positions.terminal,
        failed: positions.outcome is Failed,
    };
    let response_valid = response_fact_positions_rule(response, true);
    let turn_valid = retained_native_id_rule(evidence.conversation_id, true)
        && retained_model_rule(evidence.model, true)
        && !utc_text_result(evidence.started_at, None)
        && turn_fact_positions_rule(positions, true);
    match decision {
        TurnFactValidation::ResponseOutOfInterval => !response_valid,
        TurnFactValidation::TurnOutOfInterval => response_valid && !turn_valid,
        TurnFactValidation::Valid => response_valid && turn_valid,
    }
}

}
