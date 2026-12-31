use cma_core_store::agent_log_storage::staged_evidence::rules::{
    batch_steps, insertion, row_write, BatchRow, BatchStep, BatchWrite,
};
use vstd::prelude::*;

verus! {

pub fn replacement_preserves_key_size_and_the_credited_total(id: &str) {
    let replacement = insertion(64, 100, Some(10), id, 12);
    let overflow = insertion(64, 100, None, id, 12);
    let corrupt = insertion(12, 5, Some(6), id, 1);
    let ghost saved = replacement;
    let ghost exact = (saved matches Some(plan) && plan.row_key@ == id@
        && plan.row_bytes == 12 && plan.batch_bytes == 102)
        && overflow.is_none() && corrupt.is_none();
    assert(exact); // checks staged_insertion_plan with staged_evidence_plan_client::replacement_preserves_key_size_and_the_credited_total in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn output_changes_insert_and_other_rows_upsert_by_key() {
    proof { reveal_strlit("output_change"); reveal_strlit("other"); }
    let insert = row_write(7u64, "output_change");
    let replace = row_write(9u64, "other");
    let ghost exact = insert is Insert && (replace matches BatchWrite::Replace { filter, upsert }
        && filter.0@ == "_id"@ && filter.1 == 9 && upsert);
    assert(exact); // checks staged_ordered_row_write with staged_evidence_plan_client::output_changes_insert_and_other_rows_upsert_by_key in agent_log_strand_c::staged_evidence_preserves_limits_and_replacement
}

pub fn every_row_keeps_its_position_and_first_possible_error() {
    proof {
        reveal_strlit("output_change");
        reveal_strlit("review_snapshot");
    }
    let first = 11u64;
    let malformed = 22u64;
    let last = 33u64;
    let rows = [
        BatchRow { key: "a", kind: Some("output_change"), row: &first },
        BatchRow { key: "b", kind: None, row: &malformed },
        BatchRow { key: "c", kind: Some("review_snapshot"), row: &last },
    ];
    let steps = batch_steps(&rows);
    let empty = batch_steps::<u64>(&[]);
    let ghost exact = steps@.len() == 3 && empty@.len() == 0
        && (steps@[0] matches BatchStep::Write { row, write } && *row == 11 && write is Insert)
        && steps@[1] is InvalidRow
        && (steps@[2] matches BatchStep::Write { row, write }
            && *row == 33 && (write matches BatchWrite::Replace { filter, upsert }
                && filter.0@ == "_id"@ && filter.1@ == "c"@ && upsert));
    assert(exact); // checks staged_batch_steps with staged_evidence_plan_client::every_row_keeps_its_position_and_first_possible_error in agent_log_strand_c::staged_write_plan_keeps_order_and_preserves_the_first_error_position
}

}
