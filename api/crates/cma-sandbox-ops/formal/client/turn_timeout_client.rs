use cma_sandbox_ops::reconciliation_direct_attempt_rules::DirectStoreFailure;
use cma_sandbox_ops::worker::turn_timeout_rules::{
    turn_timeout_attempt_outcome, turn_timeout_candidate, turn_timeout_overdue_ms, turn_timeout_page_complete, turn_timeout_scan_unavailable, turn_timeout_schedule,
};

verus! {
pub fn check_turn_timeout_candidate_rule(deadline: i64) {
    let policy = 44u64;
    let selected = turn_timeout_candidate(Some((&policy, true, deadline)), deadline);
    assert(selected == Some(&policy));
    let stale = turn_timeout_candidate(Some((&policy, true, 20)), 21);
    assert(stale.is_none()); // checks turn_timeout_candidate_rule with check_turn_timeout_candidate_rule in turn_timeout::turn_timeout_candidate_rule
    let dormant = turn_timeout_candidate(Some((&policy, false, deadline)), deadline);
    assert(dormant.is_none());
    let absent = turn_timeout_candidate(None::<(&u64, bool, i64)>, deadline);
    assert(absent.is_none());
}

pub fn check_turn_timeout_page_complete_rule() {
    let full = turn_timeout_page_complete(32, 32);
    assert(!full); // checks turn_timeout_page_complete_rule with check_turn_timeout_page_complete_rule in turn_timeout::turn_timeout_page_complete_rule
    let short = turn_timeout_page_complete(31, 32);
    assert(short);
}

pub fn check_turn_timeout_overdue_ms_rule() {
    let equal = turn_timeout_overdue_ms(15, 15);
    assert(equal == 0); // checks turn_timeout_overdue_ms_rule with check_turn_timeout_overdue_ms_rule in turn_timeout::turn_timeout_overdue_ms_rule
    let future = turn_timeout_overdue_ms(i64::MIN, i64::MAX);
    assert(future == 0);
    let overflow = turn_timeout_overdue_ms(i64::MAX, i64::MIN);
    assert(overflow == i64::MAX);
    let elapsed = turn_timeout_overdue_ms(15, -3);
    assert(elapsed == 18);
}

pub fn check_turn_timeout_attempt_outcome_rule(completed: Option<Result<(), DirectStoreFailure>>) {
    let label = turn_timeout_attempt_outcome(completed);
    let timeout = turn_timeout_attempt_outcome(None);
    let conflict = turn_timeout_attempt_outcome(Some(Err(DirectStoreFailure::Conflict)));
    let unavailable = turn_timeout_attempt_outcome(Some(Err(DirectStoreFailure::Unavailable)));
    let success = turn_timeout_attempt_outcome(Some(Ok(())));
    let ghost exact = match completed {
        None => label matches Some(text) && text@ == "attempt_deadline"@,
        Some(Err(DirectStoreFailure::Conflict)) => label matches Some(text) && text@ == "changed"@,
        Some(Err(_)) => label matches Some(text) && text@ == "terminal_unconfirmed"@,
        Some(Ok(())) => label.is_none(),
    };
    let ghost concrete = timeout.unwrap()@ == "attempt_deadline"@
        && conflict.unwrap()@ == "changed"@
        && unavailable.unwrap()@ == "terminal_unconfirmed"@
        && success.is_none();
    assert(exact && concrete); // checks turn_timeout_attempt_outcome_rule with check_turn_timeout_attempt_outcome_rule in turn_timeout::turn_timeout_attempt_outcome_rule
}

pub fn check_turn_timeout_schedule_rule() {
    let schedule = turn_timeout_schedule();
    assert(schedule.interval_secs == 2 && schedule.sweep_budget_secs == 5 && schedule.activity_wait_secs == 7); // checks turn_timeout_schedule_rule with check_turn_timeout_schedule_rule in turn_timeout::dispatch_runs_immediately_and_ticks_until_shutdown
}

pub fn check_turn_timeout_scan_unavailable_rule() {
    let refused = turn_timeout_scan_unavailable(Err(17u64));
    let yielded = turn_timeout_scan_unavailable(Ok::<_, u64>(Some(false)));
    let deferred = turn_timeout_scan_unavailable(Ok::<_, u64>(None));
    assert(refused && !yielded && !deferred); // checks turn_timeout_scan_unavailable_rule with check_turn_timeout_scan_unavailable_rule in turn_timeout::scan_refusal_uses_the_original_result
}
}
