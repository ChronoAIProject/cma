verus! {
pub open spec fn turn_timeout_candidate_rule<T>(
    observed: Option<(&T, bool, i64)>, deadline: i64, result: Option<&T>,
) -> bool {
    match result {
        Some(policy) => observed == Some((policy, true, deadline)),
        None => observed.is_none() || !observed.unwrap().1 || observed.unwrap().2 != deadline,
    }
}

pub open spec fn turn_timeout_page_complete_rule(rows: usize, limit: usize, result: bool) -> bool {
    !result <==> limit <= rows
}

pub open spec fn turn_timeout_overdue_ms_rule(now: i64, deadline: i64, result: i64) -> bool {
    let elapsed = now as int - deadline as int;
    &&& (result == 0 <==> elapsed <= 0)
    &&& (result == i64::MAX <==> elapsed >= i64::MAX as int)
    &&& (0 < elapsed < i64::MAX as int ==> result as int == elapsed)
}

pub open spec fn turn_timeout_attempt_outcome_rule(
    completed: Option<Result<(), DirectStoreFailure>>,
    label: Option<&str>,
) -> bool {
    let conflict = completed matches Some(Err(failure)) && failure is Conflict;
    let completed_without_error = completed matches Some(Ok(_));
    match label {
        None => completed_without_error,
        Some(text) => {
            &&& !completed_without_error
            &&& text@ == if completed.is_none() {
                "attempt_deadline"@
            } else if conflict {
                "changed"@
            } else {
                "terminal_unconfirmed"@
            }
        }
    }
}

pub open spec fn turn_timeout_schedule_rule(schedule: TurnTimeoutSchedule) -> bool {
    &&& schedule.interval_secs == 2
    &&& schedule.sweep_budget_secs == 5
    &&& schedule.activity_wait_secs as int == schedule.interval_secs + schedule.sweep_budget_secs
}

pub open spec fn turn_timeout_scan_unavailable_rule<Error>(
    observed: Result<Option<bool>, Error>, unavailable: bool,
) -> bool {
    unavailable <==> observed is Err
}
}
