use cma_sandbox_ops::agent_worker::completion_lookup_rules::*;

verus! {
pub fn check_completion_lookup_rule<T, E>(delivery: Result<Result<T, E>, ()>) {
    let observed = completion_lookup_result(delivery);
    let exact = completion_lookup_result(Ok(Ok::<u8, u8>(7)));
    let failed = completion_lookup_result(Ok(Err::<u8, u8>(3)));
    let elapsed = completion_lookup_result::<u8, u8>(Err(()));
    assert(exact == CompletionLookup::Observed(7u8) && failed is StoreFailed && elapsed is TimedOut); // checks completion_lookup_rule with completion_lookup::check_completion_lookup_rule in completion_lookup::completion_lookup_outcomes_keep_read_and_timer_distinct
    match observed {
        CompletionLookup::Observed(value) => assert(delivery == Ok(Ok(value))),
        CompletionLookup::StoreFailed => assert(delivery is Ok && delivery->Ok_0 is Err),
        CompletionLookup::TimedOut => assert(delivery is Err),
    }
}

pub fn check_completion_timing_projection_rule(admission: Option<CompletionAdmission>) {
    let fields = completion_timing_projection(admission);
    let missing = completion_timing_projection(None);
    let exact = completion_timing_projection(Some(CompletionAdmission {
        admitted_at_ms: -17,
        desktop: Some(false),
        machine_included: Some(true),
    }));
    assert(exact == (Some(-17i64), Some(false), Some(true)) && missing == (None, None, None)); // checks completion_timing_projection_rule with completion_lookup::check_completion_timing_projection_rule in completion_lookup::completion_lookup_outcomes_keep_read_and_timer_distinct
    match admission {
        None => assert(fields == (None, None, None)),
        Some(value) => assert(fields == (Some(value.admitted_at_ms), value.desktop, value.machine_included)),
    }
}
}
