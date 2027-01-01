use cma_conversation_domain::turn_fact_rules::{
    final_turn_answer, valid_response_fact_positions, valid_turn_fact_positions,
    validate_turn_fact_evidence, ResponseFactPositions, TurnFactEvidence, TurnFactOutcome,
    TurnFactPositions, TurnFactValidation,
};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_response_fact_positions(evidence: ResponseFactPositions) {
    let actual = valid_response_fact_positions(evidence);
    let matching = ResponseFactPositions {
        turn: 3, through: 8, usage_turn: Some(3), usage: Some(8), approval: Some(5),
        prewrite: Some(5), terminal: Some(6), failed: true,
    };
    let terminal_approval = ResponseFactPositions { approval: Some(6), ..matching };
    let mismatched_usage = ResponseFactPositions { usage_turn: Some(2), ..matching };
    let valid = valid_response_fact_positions(matching);
    let refused_approval = valid_response_fact_positions(terminal_approval);
    let refused_usage = valid_response_fact_positions(mismatched_usage);
    let ghost exact_approval = actual ==> match (evidence.approval, evidence.terminal) {
        (Some(approval), Some(terminal)) => evidence.turn < approval
            && approval <= evidence.through && approval < terminal,
        _ => true,
    };
    assert(exact_approval && valid && !refused_approval && !refused_usage); // checks response_fact_positions_rule with turn_fact_rules_client::check_response_fact_positions in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}

pub fn check_turn_fact_positions(facts: TurnFactPositions) {
    let actual = valid_turn_fact_positions(facts);
    let completed = TurnFactPositions {
        turn: 3, through: 8, generation: 2, usage_turn: Some(3), usage: Some(7),
        previous: Some(1), owner: Some(2), first_assistant: Some(5),
        last_message: Some((5, true)), metadata: Some(4), terminal: Some(6),
        first_gap: None, lost_frames: 0, source_completed: true,
        outcome: TurnFactOutcome::Completed,
    };
    let no_owner = TurnFactPositions { owner: None, ..completed };
    let terminal_at_last = TurnFactPositions { terminal: Some(5), ..completed };
    let accepted = valid_turn_fact_positions(completed);
    let refused_owner = valid_turn_fact_positions(no_owner);
    let refused_terminal = valid_turn_fact_positions(terminal_at_last);
    let ghost completed_has_evidence = (actual && facts.outcome is Completed)
        ==> facts.terminal is Some && facts.source_completed && facts.lost_frames == 0;
    assert(completed_has_evidence && accepted && !refused_owner && !refused_terminal); // checks turn_fact_positions_rule with turn_fact_rules_client::check_turn_fact_positions in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}

pub fn check_final_turn_answer(completed: bool, lost_frames: u64, sequence: u64) {
    let actual = final_turn_answer(completed, lost_frames, Some((sequence, true, true)));
    let example = final_turn_answer(true, 0, Some((5, true, true)));
    let owner = final_turn_answer(true, 0, Some((5, false, true)));
    let gap = final_turn_answer(true, 1, Some((5, true, true)));
    let ghost exact = actual == (if completed && lost_frames == 0 { Some(sequence) } else { None });
    assert(exact && example == Some(5) && owner == None && gap == None); // checks final_turn_answer_rule with turn_fact_rules_client::check_final_turn_answer in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}

pub fn check_turn_fact_validation(stamp: &str)
    requires stamp.spec_bytes() == seq![57u8,57,57,57,45,49,50,45,51,49,84,50,51,58,53,57,58,53,57,90],
{
    let evidence = TurnFactEvidence {
        positions: TurnFactPositions {
            turn: 3, through: 8, generation: 2, usage_turn: Some(3), usage: Some(7),
            previous: Some(1), owner: Some(2), first_assistant: Some(5),
            last_message: Some((5, true)), metadata: Some(4), terminal: Some(6),
            first_gap: None, lost_frames: 0, source_completed: true,
            outcome: TurnFactOutcome::Completed,
        },
        response_usage_turn: None,
        response_usage_sequence: None,
        approval_change_sequence: Some(5),
        prewrite_failure_sequence: None,
        conversation_id: "c",
        model: None,
        started_at: stamp,
    };
    let accepted = validate_turn_fact_evidence(evidence);
    let invalid_stamp = TurnFactEvidence { started_at: "", ..evidence };
    let invalid_response = TurnFactEvidence { approval_change_sequence: Some(6), ..invalid_stamp };
    let turn_refusal = validate_turn_fact_evidence(invalid_stamp);
    let response_refusal = validate_turn_fact_evidence(invalid_response);
    proof {
        reveal_strlit("c");
        reveal_strlit("");
        assert("c"@ =~= seq!['c']);
        assert(vstd::utf8::encode_utf8(seq!['c']).len() == 1) by (compute);
        assert("c".spec_bytes().len() == 1);
        assert("".spec_bytes().len() == 0);
        assert(!'c'.is_whitespace());
        assert(!cma_types::clock::utc_text_result(stamp, None));
    }
    assert(accepted is Valid && turn_refusal is TurnOutOfInterval && response_refusal is ResponseOutOfInterval); // checks turn_fact_validation_rule with turn_fact_rules_client::check_turn_fact_validation in turn_fact_rules::turn_facts_keep_response_before_turn_refusals
}


}
