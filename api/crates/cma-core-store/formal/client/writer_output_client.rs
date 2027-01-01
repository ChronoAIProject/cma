use cma_core_store::agent_log_segments::writer_commit::output_rules::*;
use vstd::prelude::*;

verus! {

pub fn an_index_covers_the_captured_log() {
    let own = output_index_current(Some(9), 9);
    let old = output_index_current(Some(8), 9);
    let absent = output_index_current(None, 9);
    assert(own && !old && !absent); // checks output_index_position_rule with writer_output_client::an_index_covers_the_captured_log in agent_log_writer_commit::output_rows_are_written_once
}

proof fn names()
    ensures "output_change"@ != "turn_output"@, "output_change"@ != "tool_output"@, "turn_output"@ != "tool_output"@,
{
    reveal_strlit("output_change"); reveal_strlit("turn_output"); reveal_strlit("tool_output");
    assert("output_change"@.len() == 13 && "turn_output"@.len() == 11 && "tool_output"@.len() == 11);
    assert("turn_output"@[1] == 'u' && "tool_output"@[1] == 'o');
}

pub fn only_a_change_is_final_in_its_batch() {
    proof { names(); }
    let change = follows_batch("output_change");
    let tool = follows_batch("tool_output");
    assert(!change && tool); // checks output_replan_rule with writer_output_client::only_a_change_is_final_in_its_batch in agent_log_writer_commit::output_rows_are_written_once
}

pub fn a_new_turn_never_replaces_an_index() {
    proof { names(); }
    let first = opens_output_row::<u8>("output_change", None, Some(4), 9);
    let change = opens_output_row("output_change", Some(&1u8), Some(4), 9);
    let current = opens_output_row("turn_output", Some(&1u8), Some(9), 9);
    let new = opens_output_row("turn_output", Some(&1u8), Some(10), 9);
    let tool = opens_output_row("tool_output", Some(&1u8), Some(10), 9);
    assert(first && current && tool && !change && !new); // checks output_first_write_rule with writer_output_client::a_new_turn_never_replaces_an_index in agent_log_writer_commit::output_rows_are_written_once
}

pub fn an_original_row_is_read_once() {
    let kept = original_row(Some(&7u8));
    let first = original_row::<u8>(None);
    assert(kept == OriginalRow::Kept(&7u8) && first is Read); // checks output_original_rule with writer_output_client::an_original_row_is_read_once in agent_log_writer_commit::output_rows_are_written_once
}

pub fn one_batch_writes_a_bounded_number_of_rows() {
    let full = output_within(192, 193);
    let writes = output_within(193, 193);
    let reads = output_within(192, 194);
    assert(full && !writes && !reads); // checks output_bounds_rule with writer_output_client::one_batch_writes_a_bounded_number_of_rows in agent_log_writer_commit::output_rows_are_written_once
}

}
