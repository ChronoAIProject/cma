use cma_conversation_service::external_event_diagnostic_policy::*;

#[test]
fn total_is_recorded_on_drop_but_other_default_phases_require_completion() {
    assert!(event_phase_emitted("total", false));
    assert!(!event_phase_emitted("read", false));
    assert!(event_phase_emitted("read", true));
}

#[test]
fn start_uses_no_reason_and_cancellation_keeps_the_original_reason() {
    assert_eq!(event_phase_reason("started", "future_dropped"), "none");
    assert_eq!(event_phase_reason("cancelled", "future_dropped"), "future_dropped");
}
