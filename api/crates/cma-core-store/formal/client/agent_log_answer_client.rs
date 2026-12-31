use cma_core_store::agent_log_segments::answer::rules::{
    answer_points, has_answer_text, in_snapshot, message_turn, terminal_matches, AnswerPoints,
    MessageEvidence, MessageRole,
};
use vstd::prelude::*;

verus! {

pub fn only_positive_sequences_at_the_watermark_are_visible(sequence: u64, through: u64) {
    let general = in_snapshot(sequence, through);
    let exact = in_snapshot(8, 8);
    let zero = in_snapshot(0, 8);
    let newer = in_snapshot(9, 8);
    assert(general == (sequence != 0 && sequence <= through) && exact && !zero && !newer); // checks answer_in_snapshot with agent_log_answer_client::only_positive_sequences_at_the_watermark_are_visible in agent_log_strand_c::agent_log_answer::exact_answer_keeps_message_and_terminal_provenance
}

pub fn message_evidence_must_belong_to_the_original_sequence() {
    let accepted = message_turn(5, Some(MessageEvidence { sequence: 5, turn: 3, role: MessageRole::Agent }));
    let owner = message_turn(5, Some(MessageEvidence { sequence: 5, turn: 3, role: MessageRole::Owner }));
    let later = message_turn(5, Some(MessageEvidence { sequence: 6, turn: 3, role: MessageRole::Agent }));
    let same = message_turn(5, Some(MessageEvidence { sequence: 5, turn: 5, role: MessageRole::Agent }));
    let absent = message_turn(5, None);
    assert(accepted == Some(3) && owner == None && later == None && same == None && absent == None); // checks answer_message_owner with agent_log_answer_client::message_evidence_must_belong_to_the_original_sequence in agent_log_strand_c::agent_log_answer::exact_answer_keeps_message_and_terminal_provenance
}

pub fn nonfinal_sequence_refuses_before_the_terminal_lookup() {
    let nonfinal = answer_points(5, 3, Some(6), None);
    let absent = answer_points(5, 3, Some(5), None);
    let admitted = answer_points(5, 3, Some(5), Some(7));
    let ghost exact = nonfinal is NotFound && absent is Corrupt
        && (admitted matches AnswerPoints::Read(points) && points@[0] == 3 && points@[1] == 7);
    assert(exact); // checks answer_points_rule with agent_log_answer_client::nonfinal_sequence_refuses_before_the_terminal_lookup in agent_log_strand_c::agent_log_answer::exact_answer_keeps_message_and_terminal_provenance
}

pub fn original_completion_requires_the_exact_time_and_turn() {
    let exact = terminal_matches(3, Some("original"), Some((3, "original")));
    let wrong_time = terminal_matches(3, Some("original"), Some((3, "later")));
    let wrong_turn = terminal_matches(3, Some("original"), Some((4, "original")));
    let missing = terminal_matches(3, None, Some((3, "original")));
    assert(exact && !wrong_time && !wrong_turn && !missing); // checks answer_terminal_rule with agent_log_answer_client::original_completion_requires_the_exact_time_and_turn in agent_log_strand_c::agent_log_answer::exact_answer_keeps_message_and_terminal_provenance
}

pub fn final_answer_requires_text_after_trimming() {
    let exact = has_answer_text(&[97u8]);
    let empty = has_answer_text(&[]);
    assert(exact && !empty); // checks answer_text_rule with agent_log_answer_client::final_answer_requires_text_after_trimming in agent_log_strand_c::agent_log_answer::exact_answer_keeps_message_and_terminal_provenance
}

}
