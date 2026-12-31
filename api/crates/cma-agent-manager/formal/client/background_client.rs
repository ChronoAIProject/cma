use cma_agent_manager::{
    attempt_finish_plan, attempt_reason, attempt_start_allowed, idle_wake_plan, jitter_millis,
    shared_enter_allowed,
};
use vstd::prelude::*;

verus! {

pub fn check_shared_entry(capacity: usize, reserved: usize, foreground: usize, available: usize)
    requires reserved <= capacity,
{
    let allowed = shared_enter_allowed(capacity, reserved, foreground, available);
    let all_shared_idle = shared_enter_allowed(3, 1, 1, 2);
    let one_shared_busy = shared_enter_allowed(3, 1, 1, 1);
    let no_foreground = shared_enter_allowed(3, 1, 0, 1);
    assert(allowed == (foreground == 0 || capacity as int - reserved as int <= available as int)); // checks shared_enter_rule as shared_enter_rule with background_client::check_shared_entry in background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    assert(all_shared_idle && !one_shared_busy && no_foreground);
}

pub fn check_idle_wake(active: bool, failures: u32, pending: bool, remaining_ns: u128) {
    let plan = idle_wake_plan(active, failures, pending, remaining_ns);
    let pending_only = idle_wake_plan(false, 0, true, 1);
    let active_only = idle_wake_plan(true, 0, false, 1);
    let exhausted = idle_wake_plan(false, 5, false, 1);
    let earlier = idle_wake_plan(false, 0, false, 1);
    let same = idle_wake_plan(false, 0, false, 0);
    let ghost correct = match plan {
        None => active || failures > 0 || pending,
        Some(shorten) => !active && failures == 0 && !pending
            && (shorten <==> remaining_ns != 0),
    };
    assert(correct); // checks idle_wake_rule as idle_wake_rule with background_client::check_idle_wake in background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    assert(pending_only.is_none() && active_only.is_none() && exhausted.is_none());
    assert(earlier == Some(true) && same == Some(false));
}

pub fn check_attempt_start(active: bool, ready: bool) {
    let allowed = attempt_start_allowed(active, ready);
    let idle = attempt_start_allowed(false, true);
    let busy = attempt_start_allowed(true, true);
    let waiting = attempt_start_allowed(false, false);
    assert(allowed == (ready && !active)); // checks attempt_start_rule as attempt_start_rule with background_client::check_attempt_start in background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    assert(idle && !busy && !waiting);
}

pub fn check_attempt_reason(timed_out: bool, success: Option<bool>) {
    let reason = attempt_reason(timed_out, success);
    let timed = attempt_reason(true, Some(true));
    let yielded = attempt_reason(false, Some(false));
    let completed = attempt_reason(false, Some(true));
    let unavailable = attempt_reason(false, None);
    proof {
        reveal_strlit("deadline");
        reveal_strlit("yielded");
        reveal_strlit("complete");
        reveal_strlit("unavailable");
    }
    assert((reason@ == "deadline"@) == timed_out); // checks attempt_reason_rule as attempt_reason_rule with background_client::check_attempt_reason in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    assert(timed@ == "deadline"@ && yielded@ == "yielded"@);
    assert(completed@ == "complete"@ && unavailable@ == "unavailable"@);
}

pub fn check_finish(reason: &str, failures: u32, interval: u64) {
    let (next, completed, delay) = attempt_finish_plan(reason, failures, interval);
    let yield_plan = attempt_finish_plan("yielded", 5, 30_000);
    let complete_plan = attempt_finish_plan("complete", 6, 30_000);
    let first_failure = attempt_finish_plan("deadline", 0, 30_000);
    let saturated = attempt_finish_plan("unavailable", 6, 30_000);
    proof {
        reveal_strlit("complete");
        reveal_strlit("yielded");
        reveal_strlit("deadline");
        reveal_strlit("unavailable");
    }
    assert(next == 6 ==> delay == 60_000); // checks attempt_finish_rule as attempt_finish_rule with background_client::check_finish in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    assert(completed ==> next == 0 && delay == interval);
    assert(yield_plan == (0, false, 250) && complete_plan == (0, true, 30_000));
    assert("deadline"@ != "complete"@ && "deadline"@ != "yielded"@);
    assert("unavailable"@ != "complete"@ && "unavailable"@ != "yielded"@);
    assert(first_failure.0 == 1);
    assert((1_u64 << 1) == 2_u64) by (bit_vector);
    assert(first_failure == (1, false, 2000) && saturated == (6, false, 60_000));
}

pub fn check_jitter(millis: u64, random: u64) {
    let delay = jitter_millis(millis, random);
    let lower = jitter_millis(250, 0);
    let upper = jitter_millis(250, 62);
    let zero = jitter_millis(0, u64::MAX);
    assert((delay as int - (millis as int - millis as int / 4)) == random as int % (millis as int / 4 + 1)); // checks jitter_rule as jitter_rule with background_client::check_jitter in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    assert(250int / 4 == 62 && 0int % 63 == 0 && 62int % 63 == 62) by (compute_only);
    assert(lower == 188 && upper == 250 && zero == 0);
}

}
