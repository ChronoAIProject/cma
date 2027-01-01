use cma_core_store::agent_commands::{
    reconciliation_park::rules::{
        blocked_at, current_marker, requires_predecessor_check, select_target_loss, stored_disposition,
        StoredDisposition,
    },
    reconciliation_reason::Reason,
};
use vstd::prelude::*;

verus! {
    pub fn legacy_park_rechecks_only_if_its_exact_reason_was_unchecked(reason: &str, other: &str) {
        let legacy = requires_predecessor_check("stop_response_turn_changed", Some(true), None, None);
        let checked = requires_predecessor_check("stop_response_turn_changed", Some(true), Some(true), Some("stop_response_turn_changed"));
        let deferred = requires_predecessor_check("stop_response_turn_changed", Some(false), None, None);
        assert(legacy && !checked && !deferred); // checks unchecked_reconciliation_park_rule with reconciliation_park_client::legacy_park_rechecks_only_if_its_exact_reason_was_unchecked in reconciliation_park::legacy_park_requires_the_original_unchecked_reason

        let prior = requires_predecessor_check(reason, Some(true), Some(true), Some(other));
        assert(prior <==> reason@ != other@);
        let unchecked = requires_predecessor_check(reason, Some(true), Some(false), Some(other));
        assert(unchecked);
    }

    pub fn retained_target_loss_chooses_the_higher_priority_reason(current: Option<&str>, original: Option<&str>) {
        let highest = select_target_loss(Some("stop_response_turn_changed"), Some("stop_response_runtime_replaced"));
        let middle = select_target_loss(Some("stop_response_source_settled"), Some("stop_response_turn_changed"));
        let refused = select_target_loss(Some("invalid_evidence"), None);
        assert(highest == Some(Reason::StopResponseRuntimeReplaced) && middle == Some(Reason::StopResponseTurnChanged) && refused == None); // checks reconciliation_target_loss_priority_rule with reconciliation_park_client::retained_target_loss_chooses_the_higher_priority_reason in reconciliation_park::reconciliation_selection_keeps_reason_priority_across_both_fields

        let selected = select_target_loss(current, original);
        let selected_reversed = select_target_loss(original, current);
        assert(selected == selected_reversed);
    }

    pub fn parked_rows_dominate_and_review_only_invalid_evidence() {
        proof { reveal_strlit("invalid_evidence"); reveal_strlit("missing_evidence"); }
        let review = stored_disposition(Some(true), Some(-1), Some("invalid_evidence"));
        let ordinary = stored_disposition(Some(true), Some(9), Some("missing_evidence"));
        let later = stored_disposition(None, Some(9), Some("invalid_evidence"));
        let absent = stored_disposition(Some(false), None, None);
        assert(review == StoredDisposition::Parked { review: true } && ordinary == StoredDisposition::Parked { review: false } && later == StoredDisposition::Deferred(9) && absent == StoredDisposition::Inactive); // checks stored_park_disposition_rule with reconciliation_park_client::parked_rows_dominate_and_review_only_invalid_evidence in reconciliation_park::stored_park_disposition_keeps_current_marker_and_typed_retry
    }

    pub fn deferred_park_uses_a_strict_future_boundary(until: i64, now: i64) {
        let before = blocked_at(StoredDisposition::Deferred(9), Some(8));
        let at = blocked_at(StoredDisposition::Deferred(9), Some(9));
        let after = blocked_at(StoredDisposition::Deferred(9), Some(10));
        let unobserved = blocked_at(StoredDisposition::Deferred(9), None);
        let parked = blocked_at(StoredDisposition::Parked { review: false }, None);
        assert(before && !at && !after && !unobserved && parked); // checks stored_park_blocked_rule with reconciliation_park_client::deferred_park_uses_a_strict_future_boundary in reconciliation_park::stored_park_disposition_keeps_current_marker_and_typed_retry
        let blocked = blocked_at(StoredDisposition::Deferred(until), Some(now));
        assert(blocked == (now < until));
    }

    fn same_numeric_value(left: &i64, right: &i64) -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right }

    pub fn marker_requires_the_exact_revision_and_dispatch() {
        let null = 0i64;
        let revision = 7i64;
        let stale = 6i64;
        let dispatch = 3i64;
        let newer = 4i64;
        let no_dispatch = current_marker(Some(1), Some(&revision), Some(&revision), &null, None, None, same_numeric_value);
        let exact = current_marker(Some(1), Some(&revision), Some(&revision), &null, Some(&dispatch), Some(&dispatch), same_numeric_value);
        let wrong_dispatch = current_marker(Some(1), Some(&revision), Some(&revision), &null, Some(&dispatch), Some(&newer), same_numeric_value);
        let absent_dispatch = current_marker(Some(1), Some(&revision), Some(&revision), &null, Some(&dispatch), None, same_numeric_value);
        let wrong_revision = current_marker(Some(1), Some(&stale), Some(&revision), &null, None, None, same_numeric_value);
        let null_revision = current_marker(Some(1), Some(&null), None, &null, None, None, same_numeric_value);
        let absent_revision = current_marker(Some(1), None, None, &null, None, None, same_numeric_value);
        let unknown_version = current_marker(Some(2), Some(&null), None, &null, None, None, same_numeric_value);
        assert(no_dispatch && exact && !wrong_dispatch && !absent_dispatch && !wrong_revision && null_revision && !absent_revision && !unknown_version); // checks current_reconciliation_marker_rule with reconciliation_park_client::marker_requires_the_exact_revision_and_dispatch in reconciliation_park::marker_keeps_exact_bson_revision_and_dispatch
    }

    fn a_vague_comparison_is_no_answer() {
        let value = 7i64;
        let equal = |left: &i64, right: &i64| -> (r: bool) ensures r || !r { true };
        assert(!cma_core_store::agent_commands::reconciliation_park::rules::single_marker_answer(equal, &value, &value));
        let unread = current_marker(Some(2), Some(&value), Some(&value), &value, None, None, equal);
        assert(!unread);
    }

    /// The same marker has one answer.
    proof fn a_marker_has_one_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(
        version: Option<i32>, marker_revision: Option<&'a T>, row_revision: Option<&'a T>, missing_revision: &'a T,
        marker_sequence: Option<&'a T>, dispatch_sequence: Option<&'a T>, equal: F, one: bool, other: bool,
    )
        requires
            cma_core_store::agent_commands::reconciliation_park::rules::current_marker_answers(version, marker_revision, row_revision, missing_revision, marker_sequence, dispatch_sequence, equal),
            cma_core_store::agent_commands::reconciliation_park::rules::current_reconciliation_marker_rule(version, marker_revision, row_revision, missing_revision, marker_sequence, dispatch_sequence, equal, one),
            cma_core_store::agent_commands::reconciliation_park::rules::current_reconciliation_marker_rule(version, marker_revision, row_revision, missing_revision, marker_sequence, dispatch_sequence, equal, other),
        ensures
            one == other,
    {
    }
}
