use cma_sandbox_adapter::startup_timing_policy::{startup_cancelled, startup_outcome};

#[test]
fn startup_outcomes_keep_original_trace_labels() {
    assert_eq!(startup_outcome(Some(true)).label(), "ok");
    assert_eq!(startup_outcome(Some(false)).label(), "error");
    assert_eq!(startup_outcome(None).label(), "cancelled");
    assert!(startup_cancelled(false));
    assert!(!startup_cancelled(true));
}
