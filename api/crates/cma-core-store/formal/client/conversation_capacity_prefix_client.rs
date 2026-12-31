use cma_core_store::conversation_capacity_prefix::{
    prefix_plan, prefix_replayed, prefix_update_matched, PrefixPlan,
};
use vstd::prelude::*;

verus! {
    fn check_prefix_plan(candidate: Option<u64>, stored_matches: Option<bool>) {
        let conflict = prefix_plan(Some(37u64), Some(false));
        assert(conflict == PrefixPlan::Conflict); // checks prefix_plan_rule with conversation_capacity_prefix_client::check_prefix_plan in conversation_capacity_prefix::prefix_write_preserves_agent_and_payload_and_refuses_conflicts
        let accepted = prefix_plan(Some(37u64), Some(true));
        assert(accepted == PrefixPlan::Write(37));
        let skipped = prefix_plan(None::<u64>, Some(false));
        assert(skipped == PrefixPlan::Skip);
        let result = prefix_plan(candidate, stored_matches);
        if let PrefixPlan::Write(value) = result {
            assert(candidate == Some(value) && stored_matches != Some(false));
        }
    }

    fn check_prefix_replay(retained: bool, matched: bool) {
        let conflict = prefix_replayed(true, false);
        assert(!conflict); // checks prefix_replay_rule with conversation_capacity_prefix_client::check_prefix_replay in conversation_capacity_prefix::prefix_replay_checks_old_bytes_only_when_a_prefix_exists
        let absent = prefix_replayed(false, false);
        assert(absent);
        let result = prefix_replayed(retained, matched);
        assert(result == (!retained || matched));
    }

    fn check_prefix_update(count: u64) {
        let excess = prefix_update_matched(2);
        assert(!excess); // checks prefix_update_rule with conversation_capacity_prefix_client::check_prefix_update in conversation_capacity_prefix::prefix_update_requires_exactly_one_matched_agent
        let one = prefix_update_matched(1);
        assert(one);
        let result = prefix_update_matched(count);
        assert(result ==> count == 1);
    }
}
