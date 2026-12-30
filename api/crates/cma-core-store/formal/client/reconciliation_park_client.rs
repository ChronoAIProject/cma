use cma_core_store::agent_commands::{
    reconciliation_park::rules::{requires_predecessor_check, select_target_loss},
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
}
