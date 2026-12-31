use cma_trigger::rules::WorkerLaunchAuthority;
use cma_trigger::visitor_quota_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_visitor_quota_required(authority: WorkerLaunchAuthority) {
    let creator = visitor_quota_required(WorkerLaunchAuthority::SandboxCreator);
    assert(!creator); // checks visitor_quota_required_result with check_visitor_quota_required in visitor_quota_preserves_counter_bounds_and_daily_limit
    let visitor = visitor_quota_required(WorkerLaunchAuthority::Visitor);
    assert(visitor);
    let original = visitor_quota_required(authority);
    assert(authority is Visitor ==> original);
}

pub fn check_visitor_quota_counter(used: i64) {
    let oversized = visitor_quota_counter(Some((u32::MAX as i64) + 1));
    assert(oversized is None); // checks visitor_quota_counter_result with check_visitor_quota_counter in visitor_quota_preserves_counter_bounds_and_daily_limit
    let negative = visitor_quota_counter(Some(-1));
    assert(negative is None);
    let maximum = visitor_quota_counter(Some(u32::MAX as i64));
    assert(maximum == Some(u32::MAX));
    let missing = visitor_quota_counter(None);
    assert(missing == Some(0u32));
    if 0 <= used && used <= u32::MAX as i64 {
        let count = visitor_quota_counter(Some(used));
        assert(count is Some && count->0 as int == used as int);
    }
}

pub fn check_visitor_quota_day(timestamp: u64) {
    let last = visitor_quota_day(u64::MAX);
    assert(last is None);
    let midnight = visitor_quota_day(86_400);
    assert(midnight is Some && midnight->0.expires == 259_200); // checks visitor_quota_day_result with check_visitor_quota_day in visitor_quota_preserves_counter_bounds_and_daily_limit
    assert(midnight->0.day == 1 && midnight->0.start == 86_400 && midnight->0.reset == 172_800);
    let current = visitor_quota_day(timestamp);
    assert(current is Some ==> {
        &&& current->0.start <= timestamp < current->0.reset
        &&& current->0.reset as int == current->0.start as int + 86_400
    });
}

pub fn check_visitor_charge(census: u64, limit: u32) {
    let exhausted = visitor_charge_result(Some(2), 5, 5);
    assert(exhausted is AtLimit); // checks visitor_charge_result_spec with check_visitor_charge in visitor_quota_preserves_counter_bounds_and_daily_limit
    let corrupt = visitor_charge_result(Some(-1), 5, 5);
    assert(corrupt is Corrupt);
    let seeded = visitor_charge_result(None, 5, 6);
    assert(seeded == VisitorChargeDecision::Charge { next: 6, exists: false });
    let retained = visitor_charge_result(Some(5), 2, 6);
    assert(retained == VisitorChargeDecision::Charge { next: 6, exists: true });
    let observed = visitor_charge_result(None, census, limit);
    assert((observed is AtLimit) == (census as int >= limit as int));
    assert(match observed {
        VisitorChargeDecision::Charge { next, exists } => !exists && next as int == census as int + 1,
        _ => true,
    });
}

}
