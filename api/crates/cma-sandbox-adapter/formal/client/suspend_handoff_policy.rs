use cma_sandbox_adapter::suspend_handoff_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_freshness() {
    let initial = handoff_is_fresh(0);
    let last = handoff_is_fresh(4_999_999_999);
    let equal = handoff_is_fresh(5_000_000_000);
    let later = handoff_is_fresh(5_000_000_001);
    assert(initial && last && !equal && !later); // checks suspend_handoff_is_fresh_rule with suspend_handoff_policy::checks_freshness in native_suspend_handoff::handoff_expires_at_five_seconds
}

pub fn checks_pruning_threshold() {
    let below = handoff_cache_should_prune(255);
    let equal = handoff_cache_should_prune(256);
    let above = handoff_cache_should_prune(257);
    assert(!below && equal && above); // checks suspend_handoff_cache_should_prune_rule with suspend_handoff_policy::checks_pruning_threshold in native_suspend_handoff::handoff_pruning_starts_at_256_entries
}

}
