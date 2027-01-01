use cma_conversation_service::external_event_diagnostic_policy::*;
use vstd::prelude::*;

verus! {

pub fn total_is_recorded_on_drop_but_other_default_phases_require_completion() {
    proof { reveal_strlit("total"); reveal_strlit("read"); }
    let dropped_total = event_phase_emitted("total", false);
    let dropped_read = event_phase_emitted("read", false);
    let completed_read = event_phase_emitted("read", true);
    assert(dropped_total && !dropped_read && completed_read); // checks event_phase_emitted_rule with total_is_recorded_on_drop_but_other_default_phases_require_completion in external_event_diagnostic_policy::total_is_recorded_on_drop_but_other_default_phases_require_completion
}

pub fn start_uses_no_reason_and_cancellation_keeps_the_original_reason() {
    proof { reveal_strlit("started"); reveal_strlit("cancelled"); reveal_strlit("future_dropped"); reveal_strlit("none"); }
    let started = event_phase_reason("started", "future_dropped");
    let cancelled = event_phase_reason("cancelled", "future_dropped");
    assert(started@ == "none"@ && cancelled@ == "future_dropped"@); // checks event_phase_reason_rule with start_uses_no_reason_and_cancellation_keeps_the_original_reason in external_event_diagnostic_policy::start_uses_no_reason_and_cancellation_keeps_the_original_reason
}


pub fn completed_and_store_unavailable_have_exact_outcomes() {
    proof {
        reveal_strlit("completed");
        reveal_strlit("none");
        reveal_strlit("error");
        reveal_strlit("store_unavailable");
    }
    let completed = event_diagnostic_completion(EventDiagnostic::Complete);
    let refused = event_diagnostic_completion(EventDiagnostic::StoreUnavailable);
    assert(completed.0@ == "completed"@ && completed.1@ == "none"@ && refused.0@ == "error"@ && refused.1@ == "store_unavailable"@); // checks event_diagnostic_completion_rule with completed_and_store_unavailable_have_exact_outcomes in external_event_diagnostic_policy::completed_and_store_unavailable_have_exact_outcomes
}

}
