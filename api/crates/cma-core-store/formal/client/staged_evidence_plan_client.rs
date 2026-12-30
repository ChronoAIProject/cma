use cma_core_store::agent_log_storage::staged_evidence::rules::{insertion, row_write, BatchWrite};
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

}
