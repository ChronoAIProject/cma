use cma_core_store::sandbox_storage::retirement_log_tail::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_retirement_tail_read() {
    let empty = retirement_tail_read(0, 0);
    let extra = retirement_tail_read(0, 1);
    let single = retirement_tail_read(9, 1);
    let missing = retirement_tail_read(9, 0);
    assert(empty is Empty && extra is Refuse && single is Single && missing is Refuse); // checks retirement_tail_read_rule with retirement_log_tail_client::check_retirement_tail_read in retirement_log_tail::retained_tail_row_count_follows_the_head
}

pub fn check_retirement_tail_digest(stored: &[u8; 32], actual: &[u8; 32]) {
    let matching = retirement_tail_digest(stored, stored);
    let first = [1u8; 32];
    let second = [2u8; 32];
    let different = retirement_tail_digest(&first, &second);
    proof { assert(first@[0] != second@[0]); }
    let observed = retirement_tail_digest(stored, actual);
    assert(matching && !different && (observed <==> stored@ == actual@)); // checks retirement_tail_digest_rule with retirement_log_tail_client::check_retirement_tail_digest in retirement_log_tail::tail_digest_requires_every_original_byte
}

pub fn check_retirement_tail_header(row: &str, agent: &str) {
    let valid = retirement_tail_header(Some(row), Some(agent), row, agent);
    let missing = retirement_tail_header(Some(row), None, row, agent);
    assert(valid && !missing); // checks retirement_tail_header_rule with retirement_log_tail_client::check_retirement_tail_header in retirement_log_tail::tail_requires_both_bson_mirrors
}

pub fn check_retirement_tail_entry(agent: &str) {
    let original = retirement_tail_entry(agent, 9, agent, 9);
    let stale = retirement_tail_entry(agent, 8, agent, 9);
    assert(original && !stale); // checks retirement_tail_entry_rule with retirement_log_tail_client::check_retirement_tail_entry in retirement_log_tail::decoded_tail_requires_the_live_sequence
}

pub fn check_retirement_append_entry(agent: &str) {
    let next = retirement_append_entry(agent, agent, 9, 0, 10);
    let skip = retirement_append_entry(agent, agent, 9, 0, 11);
    let overflow = retirement_append_entry(agent, agent, u64::MAX, 0, 0);
    assert(next && !skip && !overflow); // checks retirement_append_entry_rule with retirement_log_tail_client::check_retirement_append_entry in retirement_log_tail::appended_entry_has_the_exact_next_sequence
}

pub fn check_retirement_append_bytes() {
    let last = retirement_append_bytes(32, 16_777_216);
    let over = retirement_append_bytes(32, 16_777_217);
    let overflow = retirement_append_bytes(usize::MAX, 1);
    assert(last == Some(16_777_248) && over is None && overflow is None); // checks retirement_append_bytes_rule with retirement_log_tail_client::check_retirement_append_bytes in retirement_log_tail::bson_document_and_pending_bytes_have_exact_bounds
}

pub fn check_retirement_append_totals() {
    let success = retirement_append_totals(8, 1, 100, 15, 9, 115, 9);
    let sequence = retirement_append_totals(u64::MAX, 1, usize::MAX, 1, 9, 115, 0);
    let capacity = retirement_append_totals(8, 2, 100, 15, 9, 115, 0);
    let checkpoint = retirement_append_totals(8, 1, 100, 15, 9, 115, 0);
    let ghost exact = success == Ok(AppendTotals { head: 9, bytes: 115 })
        && sequence == Err(AppendRefusal::Sequence) && capacity == Err(AppendRefusal::Capacity)
        && checkpoint == Err(AppendRefusal::Checkpoint);
    assert(exact); // checks retirement_append_totals_rule with retirement_log_tail_client::check_retirement_append_totals in retirement_log_tail::sequence_capacity_and_checkpoint_refusals_are_ordered
}

fn check_retirement_tail_row() {
    let exact = retirement_tail_row(true, Some(true));
    let header = retirement_tail_row(false, Some(true));
    let entry = retirement_tail_row(true, Some(false));
    let unread = retirement_tail_row(true, None);
    assert(exact && !header && !entry && !unread); // checks retirement_tail_row_rule with retirement_log_tail_client::check_retirement_tail_row in joined_evidence::a_tail_needs_its_header_and_its_decoded_entry
}

}
