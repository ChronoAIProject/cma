use cma_core_store::lifecycle_transaction::checkpoint_receipt_rules::{
    begins_checkpoint_capture, captured_child_confirmed, receipt_database_matches,
    written_capture_fence,
};
use vstd::prelude::*;

verus! {
    pub fn only_the_begin_records_its_children() {
        let begin = begins_checkpoint_capture(false, true);
        let running = begins_checkpoint_capture(true, true);
        let finished = begins_checkpoint_capture(true, false);
        let absent = begins_checkpoint_capture(false, false);
        assert(begin && !running && !finished && !absent); // checks begins_checkpoint_capture_rule with checkpoint_receipt_client::only_the_begin_records_its_children in checkpoint_receipt::only_the_begin_of_a_capture_records_children
    }

    pub fn only_a_positive_fence_was_written() {
        let first = written_capture_fence(Some(1));
        let zero = written_capture_fence(Some(0));
        let negative = written_capture_fence(Some(-1));
        let absent = written_capture_fence(None);
        assert(first == Some(1i64) && zero is None && negative is None && absent is None); // checks written_capture_fence_rule with checkpoint_receipt_client::only_a_positive_fence_was_written in checkpoint_receipt::only_a_positive_fence_was_written_by_this_begin
    }

    pub fn a_receipt_stays_in_its_database() {
        proof { reveal_strlit("cma"); reveal_strlit("other"); }
        let same = receipt_database_matches("cma", "cma");
        let other = receipt_database_matches("cma", "other");
        assert("cma"@.len() != "other"@.len());
        assert(same && !other); // checks receipt_database_matches_rule with checkpoint_receipt_client::a_receipt_stays_in_its_database in checkpoint_receipt::a_child_is_confirmed_only_under_its_recorded_fence
    }

    pub fn a_child_needs_its_content_and_its_fence() {
        let same = captured_child_confirmed(true, Some(4), 4);
        let later = captured_child_confirmed(true, Some(5), 4);
        let missing = captured_child_confirmed(true, None, 4);
        let changed = captured_child_confirmed(false, Some(4), 4);
        assert(same && !later && !missing && !changed); // checks captured_child_confirmed_rule with checkpoint_receipt_client::a_child_needs_its_content_and_its_fence in checkpoint_receipt::a_child_is_confirmed_only_under_its_recorded_fence
    }
}
