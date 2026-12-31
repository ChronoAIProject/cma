use cma_sandbox_adapter::inspection_timing::inspection_trace_fields;

#[test]
fn inspection_distinguishes_success_failure_and_cancellation() {
    assert_eq!(inspection_trace_fields(None), (false, false));
    assert_eq!(inspection_trace_fields(Some(false)), (true, false));
    assert_eq!(inspection_trace_fields(Some(true)), (true, true));
}
