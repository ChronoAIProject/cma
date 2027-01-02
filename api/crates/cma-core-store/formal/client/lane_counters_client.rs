use cma_core_store::agent_commands::lane_counter_rules::{
    invalid_lane_counters, lane_counters, lane_lease_custody_rule, lane_lease_expiry_single_answer,
    lane_lease_has_custody, lane_scope_matches, StoredLaneFence,
};
use cma_core_store::stored_value::StoredValue;
use vstd::prelude::*;

verus! {

pub fn read_requires_the_original_lane_agent(agent: &str) {
    proof { reveal_strlit("agent-1"); reveal_strlit("agent-2"); }
    let original = lane_scope_matches(agent, Some(agent));
    let missing = lane_scope_matches(agent, None);
    let different = lane_scope_matches("agent-1", Some("agent-2"));
    assert(original && !missing && !different); // checks lane_scope_rule with read_requires_the_original_lane_agent in lane_settlement::lane_read_preserves_width_default_and_lease_custody
}

pub fn repair_notices_nonpositive_int64(order: StoredValue<i64>, fence: StoredValue<i64>) {
    let result = invalid_lane_counters(order, fence);
    let absent = invalid_lane_counters(StoredValue::Absent, StoredValue::Present(1));
    let zero = invalid_lane_counters(StoredValue::Absent, StoredValue::Present(0));
    let negative = invalid_lane_counters(StoredValue::Present(-1), StoredValue::Absent);
    let bad_order = invalid_lane_counters(StoredValue::Malformed, StoredValue::Present(0));
    let bad_fence = invalid_lane_counters(StoredValue::Present(0), StoredValue::Malformed);
    let ghost broken = (order matches StoredValue::Present(value) && value <= 0)
        || (fence matches StoredValue::Present(value) && value <= 0);
    let ghost exact = result == (if order is Malformed || fence is Malformed { Err(()) } else { Ok(broken) });
    assert(exact && absent == Ok(false) && zero == Ok(true) && negative == Ok(true) && bad_order == Err(()) && bad_fence == Err(())); // checks invalid_lane_counters_rule with repair_notices_nonpositive_int64 in lane_settlement::lane_read_preserves_width_default_and_lease_custody
}

pub fn read_accepts_only_positive_signed_counters(order: i64) {
    let defaulted = lane_counters(3, StoredLaneFence::Missing);
    let retained = lane_counters(3, StoredLaneFence::Signed(8));
    let zero = lane_counters(3, StoredLaneFence::Signed(0));
    let wrong_type = lane_counters(3, StoredLaneFence::Invalid);
    assert(defaulted == Some((3, 1)) && retained == Some((3, 8)) && zero is None && wrong_type is None); // checks lane_counters_rule with read_accepts_only_positive_signed_counters in lane_settlement::lane_read_preserves_width_default_and_lease_custody
    let dynamic = lane_counters(order, StoredLaneFence::Signed(1));
    assert((dynamic is None) == (order <= 0));
}

pub fn lease_requires_the_original_agent_and_exclusive_fence() {
    proof { reveal_strlit("agent-1"); reveal_strlit("agent-2"); }
    let current = lane_lease_has_custody("agent-1", "agent-1", 7, 8,
        || -> (parsed: bool) ensures parsed, { true });
    let next = lane_lease_has_custody("agent-1", "agent-1", 8, 8,
        || -> (parsed: bool) requires false, ensures parsed, { true });
    let bad_time = lane_lease_has_custody("agent-1", "agent-1", 7, 8,
        || -> (parsed: bool) ensures !parsed, { false });
    let wrong_agent = lane_lease_has_custody("agent-1", "agent-2", 7, 8,
        || -> (parsed: bool) requires false, ensures parsed, { true });
    let first = lane_lease_has_custody("agent-1", "agent-1", 1, 8,
        || -> (parsed: bool) ensures parsed, { true });
    assert(first && current && !next && !bad_time && !wrong_agent); // checks lane_lease_custody_rule with lease_requires_the_original_agent_and_exclusive_fence in lane_settlement::lane_read_preserves_width_default_and_lease_custody
}

proof fn a_live_lane_lease_has_one_answer<F: FnOnce() -> bool>(
    expected: &str, stored: &str, fence: u64, next: u64, read: F, one: bool, other: bool,
)
    requires lane_lease_expiry_single_answer(expected, stored, fence, next, read),
        lane_lease_custody_rule(expected, stored, fence, next, read, one),
        lane_lease_custody_rule(expected, stored, fence, next, read, other),
    ensures one == other,
{
}

fn vague_expiry_is_refused_when_the_lease_is_current() {
    let vague = || -> (parsed: bool) ensures true { false };
    assert(vague.ensures((), true) && vague.ensures((), false));
    assert(!lane_lease_expiry_single_answer("agent", "agent", 1, 2, vague));
    assert(lane_lease_expiry_single_answer("agent", "agent", 2, 2, vague));
}

}
