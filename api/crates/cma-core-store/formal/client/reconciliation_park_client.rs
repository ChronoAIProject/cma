use cma_core_store::agent_commands::reconciliation_park::rules::requires_predecessor_check;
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
}
