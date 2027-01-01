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

}
