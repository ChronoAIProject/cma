use cma_core_store::agent_commands::command_review::rules::*;
use cma_core_store::stored_value::StoredValue;
use vstd::prelude::*;

verus! {
    fn eligibility(terminal: bool, dispatched: bool, marked: bool) {
        let closed = eligible(true, true, true);
        assert(!closed); // checks review_eligible_rule with command_review_projection_client::eligibility in command_review_projection::only_open_dispatched_and_marked_commands_are_visible
        let open = eligible(false, true, true);
        assert(open);
        if eligible(terminal, dispatched, marked) {
            assert(!terminal && dispatched && marked);
        }
    }

    fn operation(saved: StoredValue<i64>, live: Option<u64>) {
        let result = exact_operation(saved, live);
        let foreign = exact_operation(StoredValue::Present(7), Some(8));
        let exact = exact_operation(StoredValue::Present(7), Some(7));
        let absent = exact_operation(StoredValue::Absent, Some(7));
        let malformed = exact_operation(StoredValue::Malformed, Some(7));
        let ghost same = saved matches StoredValue::Present(order) && live matches Some(actual)
            && order as int == actual as int;
        let ghost witnessed = result == (if saved is Malformed { Err(()) } else { Ok(same) })
            && foreign == Ok(false) && exact == Ok(true) && absent == Ok(false) && malformed == Err(());
        assert(witnessed); // checks review_operation_rule with command_review_projection_client::operation in command_review_projection::marker_must_name_the_exact_dispatched_operation
    }

    fn resume_cursor(scanned: usize, limit: usize, last: Option<u64>) {
        let more = resume(5, 4, Some(17));
        assert(more == Some(17u64)); // checks review_resume_rule with command_review_projection_client::resume_cursor in command_review_projection::lookahead_skips_filtered_rows_using_the_last_scanned_order
        let exhausted = resume(4, 4, Some(17));
        assert(exhausted.is_none());
        if let Some(order) = resume(scanned, limit, last) {
            assert(scanned > limit && last == Some(order));
        }
    }

    fn scan_prefix(rows: usize, limit: usize) {
        let actual = scan_count(rows, limit);
        let lookahead = scan_count(5, 4);
        let short = scan_count(3, 4);
        let empty = scan_count(0, 4);
        assert(actual <= rows && actual <= limit && (actual == rows || actual == limit) && lookahead == 4 && short == 3 && empty == 0); // checks review_window_rule with command_review_projection_client::scan_prefix in command_review_projection::query_examines_each_row_in_the_bounded_prefix
    }

    fn persisted_candidates() {
        let candidates = review_candidates();
        assert(candidates.owner_kind.0@ == "record.receipt.envelope.owner.kind"@ && candidates.owner_kind.1@ == "person"@ && candidates.status.0@ == "status"@ && candidates.status.1@ == "$in"@ && candidates.status.2@[2]@ == "waiting_action"@ && candidates.response.0@ == "response_id"@ && candidates.response.1@ == "$type"@ && candidates.response.2@ == "string"@ && candidates.version.1 == 1 && candidates.parked.1 && candidates.reason.1@ == "invalid_evidence"@); // checks review_candidates_rule with command_review_projection_client::persisted_candidates in command_review_projection::index_keeps_its_name_and_owner_qualified_key_order
    }
}
