use cma_core_store::command_records::{
    guard_input, stored_status, valid_failure_sidecar, valid_interruption,
};
use vstd::prelude::*;

verus! {
    fn check_status(outer: &str, nested: Option<&str>) {
        proof! { reveal_strlit("running"); reveal_strlit("in_progress"); reveal_strlit("queued"); }
        let mismatch = stored_status("running", Some("queued"));
        assert(mismatch.is_none()); // checks stored_status_rule with command_records_client::check_status in command_records::command_status_preserves_the_legacy_wire_spelling_and_filters
        let matched = stored_status("running", Some("running"));
        assert(matched.is_some() && matched.unwrap()@ == "in_progress"@);
        let result = stored_status(outer, nested);
        assert(result.is_some() == (nested.is_some() && nested.unwrap()@ == outer@));
    }

    fn check_interruption(fence: Option<i64>, cursor: Option<i64>, admitted: u64, time: bool, failed: bool) {
        let earlier = valid_interruption(Some(1), Some(9), 10, true, false);
        assert(!earlier); // checks interruption_rule with command_records_client::check_interruption in command_records::interrupted_command_requires_a_valid_fence_time_and_original_cursor
        let current = valid_interruption(Some(1), Some(9), 9, true, false);
        assert(current);
        let result = valid_interruption(fence, cursor, admitted, time, failed);
        if result {
            assert(fence.is_some() && fence.unwrap() > 0);
            assert(cursor.is_some() && cursor.unwrap() as int >= admitted as int && time && !failed);
        }
    }

    fn check_strict_marker(input: bool, terminal: bool, dispatched: bool) {
        let after_dispatch = guard_input(true, false, true);
        assert(!after_dispatch); // checks guard_input_rule with command_records_client::check_strict_marker in command_records::queued_input_marker_uses_a_strict_int32_until_dispatch_or_finality
        let before_dispatch = guard_input(true, false, false);
        assert(before_dispatch);
        let result = guard_input(input, terminal, dispatched);
        assert(result == (input && !terminal && !dispatched));
    }

    fn check_capacity_sidecar(failed: bool, dispatched: bool, legacy: bool, tag: bool) {
        let without_tag = valid_failure_sidecar(true, false, true, false);
        assert(!without_tag); // checks failure_sidecar_rule with command_records_client::check_capacity_sidecar in command_records::capacity_sidecar_requires_exact_tag_and_a_legacy_undispatched_failure
        let admissible = valid_failure_sidecar(true, false, true, true);
        assert(admissible);
        let result = valid_failure_sidecar(failed, dispatched, legacy, tag);
        if result {
            assert(!dispatched && failed && legacy && tag);
        }
    }
}
