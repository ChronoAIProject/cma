use cma_operation_runner::fenced_timeout::timeout_observation_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_timed_effect() {
    let reply = timed_effect::<_, u8>(Ok(7u16), 9, 10);
    let elapsed = timed_effect::<u16, _>(Err(1u8), 9, 10);
    let expired = timed_effect::<u16, _>(Err(1u8), 10, 10);
    assert(reply == TimedEffect::Observed(7) && elapsed is LookAgain && expired is Deadline); // checks timed_effect_rule with timeout_observation_rules_client::check_timed_effect in fenced_timeout::timeout_observation::timed_out_effect_requests_a_fresh_observation
}

pub fn check_custody_clock() {
    let unreadable = custody_clock(Err(7u8), 10);
    let waiting = custody_clock::<u8>(Ok(9), 10);
    let equality = custody_clock::<u8>(Ok(10), 10);
    let later = custody_clock::<u8>(Ok(11), 10);
    let wide = custody_clock::<u8>(Ok(i64::MIN), i64::MAX);
    assert(unreadable is LookAgain && waiting == CustodyClock::Wait(1) && equality is Expired && later is Expired && wide == CustodyClock::Wait(i64::MAX as u64)); // checks custody_clock_rule with timeout_observation_rules_client::check_custody_clock in fenced_timeout::timeout_observation::unreadable_clock_does_not_expire_custody
}

} // verus!
