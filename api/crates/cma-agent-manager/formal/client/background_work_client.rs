use cma_agent_manager::{
    background_due, pending_start, permit_selection_rule, select_work_permit, shared_permit_answers_once,
    wake_deadline, work_cancellation, work_completion, work_millis, WorkAdmission,
};
use vstd::prelude::*;

verus! {

pub fn check_due(wait_ns: u128) {
    let due = background_due(wait_ns);
    assert(due == (wait_ns == 0)); // checks background_due_rule as background_due_rule with background_work_client::check_due in background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    let now = background_due(0);
    let later = background_due(1);
    assert(now && !later);
}

pub fn check_wake_deadline(shorten: bool, old: u64, now: u64) {
    let next = wake_deadline(shorten, old, now);
    assert((shorten && next == now) || (!shorten && next == old)); // checks wake_deadline_rule as wake_deadline_rule with background_work_client::check_wake_deadline in background_boundary::foreground_allows_one_shared_chain_and_deferral_cannot_be_woken_early
    let wake = wake_deadline(true, 20u64, 10u64);
    let unchanged = wake_deadline(false, 20u64, 10u64);
    assert(wake == 10 && unchanged == 20);
}

pub fn check_pending(previous: Option<u64>, now: u64) {
    let next = pending_start(previous, now);
    assert(previous == Some(next) || (previous is None && next == now)); // checks pending_start_rule as pending_start_rule with background_work_client::check_pending in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    let initial = pending_start(None, 10u64);
    let retained = pending_start(Some(10u64), 20u64);
    assert(initial == 10 && retained == 10);
}

pub fn check_permit(startup: Option<u8>, shared: Option<u8>) {
    let selected = select_work_permit(startup, || -> (permit: Option<u8>)
        ensures permit == shared,
    { shared });
    let ghost correct = match selected {
        WorkAdmission::Acquired(permit) => match startup {
            Some(first) => permit == first,
            None => shared == Some(permit),
        },
        WorkAdmission::Defer(delay_ms) => startup is None && shared is None && delay_ms == 250,
    };
    assert(correct); // checks permit_selection_rule as permit_selection_rule with background_work_client::check_permit in background_boundary::startup_permit_takes_priority_over_shared_admission
    let missing = select_work_permit(None, || -> (permit: Option<u8>)
        ensures permit is None,
    { None });
    assert(matches!(missing, WorkAdmission::Defer(250)));
    let granted = select_work_permit(Some(1u8), || -> (permit: Option<u8>)
        requires false,
    { None });
    assert(matches!(granted, WorkAdmission::Acquired(1)));
}

proof fn a_work_permit_has_one_answer<T, F: FnOnce() -> Option<T>>(
    startup: Option<T>, shared: F, one: WorkAdmission<T>, other: WorkAdmission<T>,
)
    requires
        shared_permit_answers_once(startup, shared),
        permit_selection_rule(startup, shared, one),
        permit_selection_rule(startup, shared, other),
    ensures one == other,
{
    if startup is None {
        let first = match one {
            WorkAdmission::Acquired(permit) => Some(permit), WorkAdmission::Defer(_) => None,
        };
        let second = match other {
            WorkAdmission::Acquired(permit) => Some(permit), WorkAdmission::Defer(_) => None,
        };
        assert(shared.ensures((), first) && shared.ensures((), second));
    }
}

pub fn ambiguous_budget_is_refused_only_if_read() {
    let shared = || -> (out: Option<u8>) ensures true { None };
    assert(shared.ensures((), Some(1u8)) && shared.ensures((), None));
    assert(!shared_permit_answers_once(None, shared));
    assert(shared_permit_answers_once(Some(1u8), shared));
}

pub fn check_completion(completed: bool, prior: Option<u64>, count: u64) {
    let (pending, next) = work_completion(completed, prior, count);
    let ghost correct = if !completed {
        pending == prior && next == Some(count)
    } else {
        pending is None && match next {
            Some(n) => n as int - 1 == count as int,
            None => count == u64::MAX,
        }
    };
    assert(correct); // checks work_completion_rule as work_completion_rule with background_work_client::check_completion in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    let yielded = work_completion(false, Some(12u64), u64::MAX);
    let complete = work_completion(true, Some(12u64), 17);
    let overflow = work_completion(true, Some(12u64), u64::MAX);
    assert(yielded == (Some(12u64), Some(u64::MAX)));
    assert(complete == (None::<u64>, Some(18u64)) && overflow == (None::<u64>, None::<u64>));
}

pub fn check_millis(millis: u128) {
    let actual = work_millis(millis);
    assert(actual as int == millis as int % 18_446_744_073_709_551_616int); // checks work_millis_rule as work_millis_rule with background_work_client::check_millis in background_boundary::yielded_and_timed_out_attempts_keep_distinct_waits_and_remain_pending
    let maximum = work_millis(u64::MAX as u128);
    let low = work_millis(u64::MAX as u128 + 2);
    assert(maximum == u64::MAX && low == 1);
}

pub fn check_cancellation(finished: bool) {
    let reason = work_cancellation(finished);
    assert(match reason { None => finished, Some(label) => !finished && label@ == "cancelled"@ }); // checks work_cancellation_rule as work_cancellation_rule with background_work_client::check_cancellation in background_boundary::cancelled_attempt_defers_the_sweep
    let finished_attempt = work_cancellation(true);
    let dropped_attempt = work_cancellation(false);
    assert(finished_attempt is None && dropped_attempt is Some);
}
}
