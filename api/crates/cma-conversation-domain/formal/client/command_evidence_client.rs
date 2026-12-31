use cma_conversation_domain::command_evidence::{
    closes_approvals, evidence_prefix, matches_certified_end, matches_command_rows, next_evidence_row,
    settles_captured_head, valid_certified_row, valid_pending_approval, valid_prewrite_end, CertifiedOutcome,
    CommandRows, IndexedTurn, PrefixRefusal,
};
use cma_conversation_domain::receipt_position::{
    keeps_recorded_receipt, receipt_step, supports_reopened_output, valid_receipt_shape, ReceiptStep, RecordedReceipt,
};

verus! {

spec fn hexadecimal_text(digits: Seq<u8>) -> bool {
    digits.len() == 64 && forall |i: int| 0 <= i < 64 ==>
        (48 <= #[trigger] digits[i] <= 57 || 65 <= digits[i] <= 70 || 97 <= digits[i] <= 102)
}

pub fn check_receipt_shape(conversation: &str, digest: &str) {
    let named = valid_receipt_shape(conversation, 1, digest);
    let unstarted = valid_receipt_shape(conversation, 0, digest);
    assert((named <==> conversation.spec_bytes().len() <= 4096 && hexadecimal_text(digest.spec_bytes())) && !unstarted); // checks receipt_shape_rule with check_receipt_shape in receipt_position::a_receipt_names_a_position_and_a_digest
}

pub fn check_receipt_step() {
    let held = RecordedReceipt { same_stream: true, cursor: 4, same_payload: true };
    let first = receipt_step(None, 1);
    let late_start = receipt_step(None, 2);
    let next = receipt_step(Some(held), 5);
    let same = receipt_step(Some(held), 4);
    let earlier = receipt_step(Some(RecordedReceipt { same_payload: false, ..held }), 3);
    let changed = receipt_step(Some(RecordedReceipt { same_payload: false, ..held }), 4);
    let skipped = receipt_step(Some(held), 6);
    let foreign = receipt_step(Some(RecordedReceipt { same_stream: false, ..held }), 5);
    assert(first is Next && next is Next && same is Replayed && earlier is Replayed && late_start is Discontinuous && changed is Discontinuous && skipped is Discontinuous && foreign is Discontinuous); // checks receipt_step_rule with check_receipt_step in receipt_position::receipts_of_one_stream_advance_by_one
}

pub fn check_reopened_checkpoint() {
    let earlier = supports_reopened_output(2, Some(3), 7, 7, false);
    let current = supports_reopened_output(3, Some(3), 9, 7, true);
    let ahead = supports_reopened_output(2, Some(3), 8, 7, false);
    let same_generation = supports_reopened_output(3, Some(3), 7, 7, false);
    let no_runtime = supports_reopened_output(2, None, 7, 7, true);
    assert(earlier && current && !ahead && !same_generation && !no_runtime); // checks reopened_checkpoint_rule with check_reopened_checkpoint in receipt_position::a_reopened_conversation_needs_a_supporting_checkpoint
}

pub fn check_kept_receipt() {
    let silent = keeps_recorded_receipt(None, Some(4), false);
    let late = keeps_recorded_receipt(Some(3), Some(4), true);
    let same = keeps_recorded_receipt(Some(4), Some(4), true);
    let ordinary = keeps_recorded_receipt(Some(3), Some(4), false);
    let unrecorded = keeps_recorded_receipt(None, None, true);
    assert(silent && late && !same && !ordinary && !unrecorded); // checks kept_receipt_rule with check_kept_receipt in receipt_position::a_late_terminal_keeps_the_later_receipt
}

pub fn check_evidence_row() {
    let next = next_evidence_row(false, true, true, 4, 5);
    let last = next_evidence_row(false, true, true, u64::MAX, u64::MAX);
    let gap = next_evidence_row(false, true, true, 4, 6);
    let sealed = next_evidence_row(true, true, true, 4, 5);
    let foreign = next_evidence_row(false, false, true, 4, 5);
    let undated = next_evidence_row(false, true, false, 4, 5);
    assert(next && !last && !gap && !sealed && !foreign && !undated); // checks evidence_row_rule with check_evidence_row in command_evidence::evidence_reads_every_row_of_one_agent
}

pub fn check_evidence_prefix() {
    let start = evidence_prefix(true, 6, 7);
    let control = evidence_prefix(false, 6, 7);
    let distant = evidence_prefix(true, 6, 8);
    let empty = evidence_prefix(true, 0, 1);
    assert(start == Ok::<u64, PrefixRefusal>(5) && control == Err::<u64, _>(PrefixRefusal::NotAnOrdinaryMessage) && distant == control && empty == Err::<u64, _>(PrefixRefusal::NoEarlierRow)); // checks evidence_prefix_rule with check_evidence_prefix in command_evidence::only_an_ordinary_message_starts_at_its_dispatch
}

pub fn check_command_rows() {
    let facts = IndexedTurn { turn: 7, end: Some(12), prewrite: Some(11), approval: Some(9) };
    let message = CommandRows {
        message: true, start: 7, fence: 6, delivery: 11, terminal: Some(12), prewrite: Some(11), approval: Some(9),
    };
    let control = CommandRows { message: false, fence: 10, prewrite: None, ..message };
    let sent = matches_command_rows(message, 6, facts);
    let controlled = matches_command_rows(control, 10, facts);
    let other = matches_command_rows(message, 5, facts);
    let early = matches_command_rows(CommandRows { fence: 7, ..control }, 7, facts);
    let ended = matches_command_rows(CommandRows { fence: 12, delivery: 12, ..control }, 12, facts);
    let unnamed = matches_command_rows(CommandRows { terminal: None, ..message }, 6, facts);
    assert(sent && controlled && !other && !early && !ended && !unnamed); // checks command_rows_rule with check_command_rows in command_evidence::command_rows_repeat_the_turn_index
}

pub fn check_approval_close() {
    let rows = CommandRows {
        message: true, start: 7, fence: 6, delivery: 8, terminal: None, prewrite: None, approval: Some(9),
    };
    let closed = closes_approvals(true, false, rows, 10);
    let pending = closes_approvals(true, true, rows, 10);
    let same_row = closes_approvals(true, false, rows, 9);
    let other_row = closes_approvals(false, false, rows, 10);
    let finished = closes_approvals(true, false, CommandRows { terminal: Some(9), ..rows }, 10);
    let control = closes_approvals(true, false, CommandRows { message: false, ..rows }, 10);
    let before_turn = closes_approvals(true, false, CommandRows { delivery: 6, approval: None, ..rows }, 7);
    assert(closed && !pending && !same_row && !other_row && !finished && !control && !before_turn); // checks approval_close_rule with check_approval_close in command_evidence::a_lifecycle_end_closes_only_settled_approvals
}

pub fn check_pending_approval() {
    let facts = IndexedTurn { turn: 7, end: None, prewrite: None, approval: Some(9) };
    let last = valid_pending_approval(facts, true, 9);
    let later = valid_pending_approval(facts, true, 10);
    let start = valid_pending_approval(facts, true, 7);
    let resolved = valid_pending_approval(facts, false, 9);
    let ended = valid_pending_approval(IndexedTurn { end: Some(12), ..facts }, true, 9);
    let unchanged = valid_pending_approval(IndexedTurn { approval: None, ..facts }, true, 9);
    assert(last && !later && !start && !resolved && !ended && !unchanged); // checks pending_approval_rule with check_pending_approval in command_evidence::a_pending_approval_belongs_to_the_open_turn
}

pub fn check_prewrite_end() {
    let exact = valid_prewrite_end(11, Some(12), true, true);
    let distant = valid_prewrite_end(10, Some(12), true, true);
    let open = valid_prewrite_end(11, None, true, true);
    let other = valid_prewrite_end(11, Some(12), false, true);
    let later = valid_prewrite_end(11, Some(12), true, false);
    assert(exact && !distant && !open && !other && !later); // checks prewrite_end_rule with check_prewrite_end in command_evidence::a_prewrite_failure_ends_its_turn
}

pub fn check_certified_row() {
    let first = valid_certified_row(1, 9, true, true);
    let head = valid_certified_row(9, 9, true, true);
    let zero = valid_certified_row(0, 9, true, true);
    let ahead = valid_certified_row(10, 9, true, true);
    let foreign = valid_certified_row(1, 9, false, true);
    let undated = valid_certified_row(1, 9, true, false);
    assert(first && head && !zero && !ahead && !foreign && !undated); // checks certified_row_rule with check_certified_row in command_evidence::certified_rows_stay_inside_the_captured_log
}

pub fn check_certified_end() {
    let done = Some(TurnEndPoint::Completed { turn: 7 });
    let failure = Some(TurnEndPoint::Failed { turn: 7, certified: true });
    let open = matches_certified_end(7, None, CertifiedOutcome::Active, false, 0, false);
    let completed = matches_certified_end(7, done, CertifiedOutcome::Completed, true, 0, true);
    let lost = matches_certified_end(7, done, CertifiedOutcome::Failed, true, 1, true);
    let failed = matches_certified_end(7, failure, CertifiedOutcome::Failed, false, 0, true);
    let whole = matches_certified_end(7, done, CertifiedOutcome::Failed, true, 0, true);
    let sourced = matches_certified_end(7, failure, CertifiedOutcome::Failed, true, 1, true);
    let missing = matches_certified_end(7, None, CertifiedOutcome::Completed, true, 0, false);
    let other_time = matches_certified_end(7, done, CertifiedOutcome::Completed, true, 0, false);
    assert(open && completed && lost && failed && !whole && !sourced && !missing && !other_time); // checks certified_end_rule with check_certified_end in command_evidence::a_certified_end_repeats_the_original_terminal
}

pub fn check_settled_head() {
    let exact = settles_captured_head(true, true, 9, 9, Some(9));
    let first = settles_captured_head(true, true, 9, 9, None);
    let partial = settles_captured_head(true, true, 8, 9, None);
    let observed_later = settles_captured_head(true, true, 9, 9, Some(10));
    let unseen = settles_captured_head(true, false, 9, 9, None);
    let other = settles_captured_head(false, true, 9, 9, None);
    assert(exact && first && !partial && !observed_later && !unseen && !other); // checks settled_head_rule with check_settled_head in command_evidence::evidence_settles_only_at_the_captured_head
}

}
