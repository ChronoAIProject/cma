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

#[test]
fn completed_and_store_unavailable_have_exact_outcomes() {
    for (diagnostic, result) in [
        (EventDiagnostic::Complete, ("completed", "none")),
        (EventDiagnostic::NotFound, ("error", "not_found")),
        (EventDiagnostic::StoreUnavailable, ("error", "store_unavailable")),
        (EventDiagnostic::LedgerRefused, ("error", "ledger_refusal")),
        (EventDiagnostic::Access("revalidation_required"), ("error", "revalidation_required")),
        (EventDiagnostic::AuthorityUnavailable, ("error", "authority_unavailable")),
        (EventDiagnostic::AuthorityRefused, ("error", "authority_refusal")),
        (EventDiagnostic::InvalidInput, ("error", "invalid_input")),
        (EventDiagnostic::ModelMismatch, ("error", "model_mismatch")),
    ] {
        assert_eq!(event_diagnostic_completion(diagnostic), result);
    }
}
