use cma_conversation_domain::dispatch_evidence::{
    deadline_ends_command, deadline_settles_checkpoint, dispatch_is_open, dispatch_turn_is_current,
    holds_fenced_operation, holds_first_dispatch, may_hold_unpublished_open, message_follows_control,
    valid_interrupting_message, valid_steering_binding, DispatchMark, OpeningStage, SteeringRecord,
};
use cma_conversation_domain::read_evidence::{
    accept_answer_turn, answer_search_step, evidence_window, full_log_failure_step, remaining_read_budget,
    valid_read_row, valid_retained_prefix, AnswerSearchStep, AnswerTurnRefusal, FullLogRow, FullLogStep,
};
use cma_conversation_domain::semantic_output::{append_bounded, bounded_prefix, bounded_prefix_rule, bounded_ref};
use cma_conversation_domain::transcript_records::is_private_prefix_notice;

verus! {

pub fn check_read_row() {
    let exact = valid_read_row(4, 4, true, true);
    let other = valid_read_row(4, 5, true, true);
    let foreign = valid_read_row(4, 4, false, true);
    let undated = valid_read_row(4, 4, true, false);
    assert(exact && !other && !foreign && !undated); // checks read_row_rule with check_read_row in read_evidence::evidence_is_the_requested_dated_row
}

pub fn check_read_budget() {
    let rest = remaining_read_budget(8, 3);
    let spent = remaining_read_budget(8, 8);
    let refused = remaining_read_budget(8, 9);
    assert(rest == Some(5usize) && spent == Some(0usize) && refused is None); // checks read_budget_rule with check_read_budget in read_evidence::every_row_uses_up_its_size
}

pub fn check_evidence_window() {
    let short = evidence_window(4, 6, 8);
    let exact = evidence_window(4, 12, 8);
    let long = evidence_window(4, 13, 8);
    let last = evidence_window(u64::MAX, u64::MAX, 8);
    assert(short == (6u64, false) && exact == (12u64, false) && long == (12u64, true) && last == (u64::MAX, false)); // checks evidence_window_rule with check_evidence_window in read_evidence::a_search_ends_at_the_head_or_its_limit
}

pub fn check_answer_turn() {
    let inside = accept_answer_turn(2, 4, 6, 4);
    let long = accept_answer_turn(2, 4, 7, 4);
    let unnamed = accept_answer_turn(0, 4, 6, 8);
    let late = accept_answer_turn(4, 4, 6, 8);
    assert(inside is Ok && long == Err::<(), _>(AnswerTurnRefusal::TooLong) && unnamed == Err::<(), _>(AnswerTurnRefusal::NotFound) && late == unnamed); // checks answer_turn_rule with check_answer_turn in read_evidence::an_answer_lies_inside_a_bounded_turn
}

pub fn check_answer_search() {
    let done = answer_search_step(true, false, true, false);
    let after = answer_search_step(true, false, true, true);
    let message = answer_search_step(false, true, false, false);
    let gap = answer_search_step(false, false, true, false);
    let other = answer_search_step(false, false, false, true);
    assert(done is Completed && after is Broken && message is LaterMessage && gap is Broken && other is Continue); // checks answer_search_rule with check_answer_search in read_evidence::the_last_message_of_a_completed_turn_is_final
}

pub fn check_retained_prefix() {
    let kept = valid_retained_prefix(false, false, false, 4, 6, 8);
    let empty = valid_retained_prefix(true, false, false, 4, 6, 8);
    let closed = valid_retained_prefix(false, true, false, 4, 6, 8);
    let foreign = valid_retained_prefix(false, false, true, 4, 6, 8);
    let later = valid_retained_prefix(false, false, false, 7, 6, 8);
    let head = valid_retained_prefix(false, false, false, 4, 8, 8);
    assert(kept && !empty && !closed && !foreign && !later && !head); // checks retained_prefix_rule with check_retained_prefix in read_evidence::retained_text_belongs_to_an_open_turn
}

pub fn check_full_log_failure() {
    let fact = full_log_failure_step(None, 4, 7, FullLogRow::Fact);
    let failed = full_log_failure_step(None, 4, 8, FullLogRow::CapacityFailure { turn: 4 });
    let other = full_log_failure_step(None, 4, 8, FullLogRow::CapacityFailure { turn: 3 });
    let settled = full_log_failure_step(Some(8), 4, 9, FullLogRow::AgentFailed { same_time: true });
    let late = full_log_failure_step(Some(8), 4, 10, FullLogRow::AgentFailed { same_time: true });
    let undone = full_log_failure_step(Some(8), 4, 9, FullLogRow::AgentFailed { same_time: false });
    assert(fact is Continue && failed is Failed && other is Invalid && settled == (FullLogStep::Settled { failure: 8 }) && late is Invalid && undone is Invalid); // checks full_log_failure_rule with check_full_log_failure in read_evidence::a_full_log_fails_its_turn_and_then_its_agent
}

pub fn check_dispatch_turn() {
    let mark = DispatchMark { operation: 6, turn: 4, generation: 2 };
    let current = dispatch_turn_is_current(mark, Some(4), Some(2), true);
    let later = dispatch_turn_is_current(mark, Some(5), Some(2), true);
    let idle = dispatch_turn_is_current(mark, None, Some(2), true);
    let reopened = dispatch_turn_is_current(mark, Some(4), Some(3), true);
    let other = dispatch_turn_is_current(mark, Some(4), Some(2), false);
    assert(current && !later && !idle && !reopened && !other); // checks dispatch_turn_rule with check_dispatch_turn in dispatch_evidence::a_dispatch_belongs_to_the_active_turn
}

pub fn check_fenced_operation() {
    let mark = DispatchMark { operation: 6, turn: 4, generation: 2 };
    let held = holds_fenced_operation(mark, Some(mark), true);
    let none = holds_fenced_operation(mark, None, true);
    let written = holds_fenced_operation(mark, Some(mark), false);
    let later = holds_fenced_operation(mark, Some(DispatchMark { operation: 7, turn: 4, generation: 2 }), true);
    let turn = holds_fenced_operation(mark, Some(DispatchMark { operation: 6, turn: 5, generation: 2 }), true);
    let reopened = holds_fenced_operation(mark, Some(DispatchMark { operation: 6, turn: 4, generation: 3 }), true);
    assert(held && !none && !written && !later && !turn && !reopened); // checks fenced_operation_rule with check_fenced_operation in dispatch_evidence::only_the_fenced_operation_may_be_written
}

pub fn check_dispatch_open() {
    let open = dispatch_is_open(true, false, true, false);
    let gone = dispatch_is_open(false, false, true, false);
    let stopping = dispatch_is_open(true, true, true, false);
    let paused = dispatch_is_open(true, false, false, false);
    let capturing = dispatch_is_open(true, false, true, true);
    assert(open && !gone && !stopping && !paused && !capturing); // checks dispatch_open_rule with check_dispatch_open in dispatch_evidence::input_needs_a_live_agent_and_an_active_parent
}

pub fn check_first_dispatch() {
    let mark = DispatchMark { operation: 6, turn: 4, generation: 2 };
    let held = holds_first_dispatch(mark, Some((6, Some(4))));
    let none = holds_first_dispatch(mark, None);
    let unbound = holds_first_dispatch(mark, Some((6, None)));
    let turn = holds_first_dispatch(mark, Some((6, Some(5))));
    let fence = holds_first_dispatch(mark, Some((7, Some(4))));
    assert(held && !none && !unbound && !turn && !fence); // checks first_dispatch_rule with check_first_dispatch in dispatch_evidence::a_first_message_keeps_its_fence_and_turn
}

pub fn check_steering_binding() {
    let record = SteeringRecord {
        own_command: true, response: false, operation: 6, turn: 4, target: Some(4), same_time: true,
        older_than_agent: false,
    };
    let bound = valid_steering_binding(record, 6);
    let other = valid_steering_binding(record, 7);
    let late = valid_steering_binding(SteeringRecord { turn: 6, target: Some(6), ..record }, 6);
    let untargeted = valid_steering_binding(SteeringRecord { target: None, ..record }, 6);
    let foreign = valid_steering_binding(SteeringRecord { own_command: false, ..record }, 6);
    let answered = valid_steering_binding(SteeringRecord { response: true, ..record }, 6);
    let undated = valid_steering_binding(SteeringRecord { same_time: false, ..record }, 6);
    let older = valid_steering_binding(SteeringRecord { older_than_agent: true, ..record }, 6);
    assert(bound && !other && !late && !untargeted && !foreign && !answered && !undated && !older); // checks steering_binding_rule with check_steering_binding in dispatch_evidence::a_steering_message_names_its_own_command
}

pub fn check_message_order() {
    let next = message_follows_control(4, 5);
    let same = message_follows_control(4, 4);
    let last = message_follows_control(u64::MAX, 0);
    assert(next == Some(true) && same == Some(false) && last is None); // checks message_order_rule with check_message_order in dispatch_evidence::an_interrupting_message_follows_its_interrupt
}

pub fn check_interrupting_message() {
    let valid = valid_interrupting_message(true, true, true, Some(4), 4);
    let control = valid_interrupting_message(false, true, true, Some(4), 4);
    let silent = valid_interrupting_message(true, false, true, Some(4), 4);
    let other = valid_interrupting_message(true, true, false, Some(4), 4);
    let ordinary = valid_interrupting_message(true, true, true, None, 4);
    let turn = valid_interrupting_message(true, true, true, Some(3), 4);
    assert(valid && !control && !silent && !other && !ordinary && !turn); // checks interrupting_message_rule with check_interrupting_message in dispatch_evidence::an_interrupting_message_waits_for_the_interrupted_turn
}

pub fn check_unpublished_open() {
    let starting = may_hold_unpublished_open(Some(1), false, false, OpeningStage::Starting, false);
    let ended = may_hold_unpublished_open(Some(1), false, false, OpeningStage::Ended, true);
    let leased = may_hold_unpublished_open(Some(1), false, false, OpeningStage::Starting, true);
    let running = may_hold_unpublished_open(Some(1), false, false, OpeningStage::Other, false);
    let ready = may_hold_unpublished_open(Some(1), true, false, OpeningStage::Ended, false);
    let busy = may_hold_unpublished_open(Some(1), false, true, OpeningStage::Ended, false);
    let second = may_hold_unpublished_open(Some(2), false, false, OpeningStage::Ended, false);
    assert(starting && ended && !leased && !running && !ready && !busy && !second); // checks unpublished_open_rule with check_unpublished_open in dispatch_evidence::only_a_first_open_may_be_unpublished
}

pub fn check_expiring_command() {
    let target = DispatchMark { operation: 6, turn: 4, generation: 2 };
    let ends = deadline_ends_command(target, target, true, true, false);
    let other = deadline_ends_command(target, target, false, true, false);
    let control = deadline_ends_command(target, target, true, false, false);
    let finished = deadline_ends_command(target, target, true, true, true);
    let turn = deadline_ends_command(target, DispatchMark { operation: 6, turn: 5, generation: 2 }, true, true, false);
    let operation = deadline_ends_command(target, DispatchMark { operation: 7, turn: 4, generation: 2 }, true, true, false);
    let reopened = deadline_ends_command(target, DispatchMark { operation: 6, turn: 4, generation: 3 }, true, true, false);
    assert(ends && !other && !control && !finished && !turn && !operation && !reopened); // checks expiring_command_rule with check_expiring_command in dispatch_evidence::a_deadline_ends_only_its_own_command
}

pub fn check_expiring_checkpoint() {
    let current = deadline_settles_checkpoint(2, 2, false, true);
    let empty = deadline_settles_checkpoint(1, 2, true, false);
    let later = deadline_settles_checkpoint(3, 2, true, true);
    let other = deadline_settles_checkpoint(2, 2, false, false);
    assert(current && empty && !later && !other); // checks expiring_checkpoint_rule with check_expiring_checkpoint in dispatch_evidence::a_deadline_keeps_text_of_the_current_turn
}

pub fn check_private_prefix_notice() {
    let notice = "This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export.";
    let exact = is_private_prefix_notice("agent_log_capacity_exceeded", notice);
    let wrong_class = is_private_prefix_notice("agent_turn_failed", notice);
    let ordinary = is_private_prefix_notice("agent_log_capacity_exceeded", "history is full");
    proof {
        reveal_strlit("agent_log_capacity_exceeded");
        reveal_strlit("agent_turn_failed");
        reveal_strlit("history is full");
        reveal_strlit("This Agent cannot continue because its conversation history is full. Some partial output could not be saved in the conversation history. It is retained privately; contact support to recover it through an operator export.");
    }
    assert(exact && !wrong_class && !ordinary); // checks private_prefix_notice_rule with check_private_prefix_notice in transcript_records::only_the_original_capacity_notice_exposes_a_private_prefix
}

proof fn ascii_scalar_is_one_byte(text: &str)
    ensures
        text@.len() == 1 && (text@[0] as int) < 128 ==> text.spec_bytes() == seq![text@[0] as u8]
            && vstd::utf8::is_char_boundary(text.spec_bytes(), 1),
{
    if text@.len() == 1 && (text@[0] as int) < 128 {
        assert(is_ascii(text));
        is_ascii_spec_bytes(text);
        assert(text.spec_bytes() =~= seq![text@[0] as u8]);
        encode_utf8_valid_utf8(text@);
        is_char_boundary_start_end_of_seq(text.spec_bytes());
    }
}

pub fn check_bounded_prefix() {
    let fits = bounded_prefix("A", 1);
    let zero = bounded_prefix("A", 0);
    proof {
        reveal_strlit("A");
        ascii_scalar_is_one_byte("A");
    }
    assert(fits.spec_bytes() == seq![b'A'] && zero.spec_bytes() == Seq::<u8>::empty()); // checks bounded_prefix_rule with check_bounded_prefix in semantic_output::bounded_text_keeps_utf8_boundaries
}

pub fn check_bounded_prefix_copy() {
    let fits = bounded_ref("A", 1);
    let zero = bounded_ref("A", 0);
    proof {
        reveal_strlit("A");
        ascii_scalar_is_one_byte("A");
    }
    assert(vstd::utf8::encode_utf8(fits@) == seq![b'A'] && vstd::utf8::encode_utf8(zero@) == Seq::<u8>::empty()); // checks bounded_prefix_copy_rule with check_bounded_prefix_copy in semantic_output::bounded_text_keeps_utf8_boundaries
}

pub fn check_appended_bounded_text() {
    let mut text = "A".to_owned();
    let ghost before = text@;
    append_bounded(&mut text, "x", 2);
    let ghost after = text@;
    append_bounded(&mut text, "z", 1);
    proof {
        reveal_strlit("A");
        reveal_strlit("x");
        ascii_scalar_is_one_byte("A");
        ascii_scalar_is_one_byte("x");
        assert(before =~= seq!['A']);
        assert("x"@ =~= seq!['x']);
        vstd::utf8::encode_utf8_concat(before, "x"@);
        assert(vstd::utf8::encode_utf8(before + "x"@).len() == 2);
        let appended = choose |prefix: Seq<char>| bounded_prefix_rule("x", 1, prefix)
            && after =~= before + prefix;
        if bounded_prefix_rule("x", 1, appended) && after =~= before + appended {
            assert(vstd::utf8::encode_utf8(appended).len() == 1);
            assert(vstd::utf8::encode_utf8(appended) =~= seq![b'x']);
            vstd::utf8::encode_utf8_decode_utf8(appended);
            vstd::utf8::encode_utf8_decode_utf8("x"@);
            assert(appended == "x"@);
            assert(text@ == after);
        }
    }
    assert(after =~= seq!['A', 'x'] && text@ == after); // checks appended_bounded_text with check_appended_bounded_text in semantic_output::bounded_text_keeps_utf8_boundaries
}

}
