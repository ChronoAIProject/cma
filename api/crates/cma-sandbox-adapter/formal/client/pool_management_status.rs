use cma_sandbox_adapter::management_status_policy::*;
use vstd::prelude::*;

verus! {

pub fn pool_target_requires_a_bounded_replica_count() {
    let missing = native_pool_target_value(None);
    let zero = native_pool_target_value(Some(0));
    let exact = native_pool_target_value(Some(1_000));
    let large = native_pool_target_value(Some(1_001));
    assert(missing is None && zero == Some(0) && exact == Some(1_000) && large is None); // checks native_pool_target_rule with pool_management_status::pool_target_requires_a_bounded_replica_count in pool_management_status::pool_target_reads_only_a_bounded_unsigned_replica_count
}

pub fn pool_readiness_uses_only_the_current_generation() {
    let stale = native_pool_ready_value(Some(7), Some(6), Some(None));
    let no_generation = native_pool_ready_value(None, None, Some(None));
    let zero = native_pool_ready_value(Some(0), Some(0), Some(None));
    let missing_count = native_pool_ready_value(Some(7), Some(7), None);
    let invalid = native_pool_ready_value(Some(7), Some(7), Some(None));
    let exact = native_pool_ready_value(Some(7), Some(7), Some(Some(10_000)));
    let excess = native_pool_ready_value(Some(7), Some(7), Some(Some(10_001)));
    assert(stale == (false, Some(0)) && no_generation == (false, Some(0)) && zero == (false, Some(0)) && missing_count == (true, Some(0)) && invalid == (true, None) && exact == (true, Some(10_000)) && excess == (true, None)); // checks native_pool_ready_rule with pool_management_status::pool_readiness_uses_only_the_current_generation in pool_management_status::pool_ready_ignores_stale_generation_and_refuses_invalid_fresh_counts
}

pub fn canary_target_requires_exactly_zero_spares() {
    let empty = native_pool_canary_target_allowed(true, 0);
    let extra = native_pool_canary_target_allowed(true, 1);
    let ordinary = native_pool_canary_target_allowed(false, 1);
    assert(empty && !extra && ordinary); // checks native_pool_canary_target_rule with pool_management_status::canary_target_requires_exactly_zero_spares in pool_management_status::pool_canary_target_requires_zero_only_for_canaries
}

}
