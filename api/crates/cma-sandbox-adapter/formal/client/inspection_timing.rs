use cma_sandbox_adapter::inspection_timing::inspection_trace_fields;
use vstd::prelude::*;

verus! {
pub fn check_inspection_trace_fields(result: Option<bool>) {
    let fields = inspection_trace_fields(result);
    assert(fields.1 ==> fields.0);
    let cancelled = inspection_trace_fields(None);
    let failed = inspection_trace_fields(Some(false));
    let succeeded = inspection_trace_fields(Some(true));
    assert(cancelled == (false, false) && failed == (true, false) && succeeded == (true, true)); // checks inspection_trace_fields_rule with check_inspection_trace_fields in inspection_timing::inspection_distinguishes_success_failure_and_cancellation
}
}
