use cma_usage::{
    allocation_deadline_outcome,
    sandbox_metrics::MetricsError,
};
use vstd::prelude::*;

verus! {

pub fn check_timeout_result(value: u64) {
    let success = allocation_deadline_outcome(Some(Ok(value)));
    assert(success.result == Ok(value));
    assert(!success.trace_timeout);
    let literal = allocation_deadline_outcome(Some(Ok(17u64)));
    assert(literal.result == Ok(17));
    let application_error = allocation_deadline_outcome::<u64>(Some(Err(MetricsError::Forbidden)));
    assert(application_error.result is Err && application_error.result->Err_0 is Forbidden);
    assert(!application_error.trace_timeout);
    let elapsed = allocation_deadline_outcome::<u64>(None);
    assert(elapsed.result is Err && elapsed.result->Err_0 is Unavailable);
    assert(elapsed.trace_timeout); // checks allocation_deadline_rule as allocation_deadline_outcome with check_timeout_result in store::usage_reports::allocation_deadline::tests::allocation_interval_stage_accepts_bounded_work_and_preserves_errors
}

}
