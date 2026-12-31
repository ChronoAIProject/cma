use cma_sandbox_adapter::relay_readiness_retry_policy::*;
use vstd::prelude::*;

verus! {

pub fn scoped_retry_requires_initial_status_without_an_owner() {
    let initial = relay_bind_scope(Some(8u8), false);
    let owned = relay_bind_scope(Some(8u8), true);
    let absent = relay_bind_scope(None::<u8>, false);
    assert(initial == Some(8u8) && owned.is_none() && absent.is_none()); // checks relay_bind_scope_rule with relay_readiness_retry::scoped_retry_requires_initial_status_without_an_owner in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

pub fn retained_text_checks_the_original_value() {
    proof { reveal_strlit("before"); reveal_strlit("after"); }
    let matches = relay_retained_text(Some("before"), "before");
    let changed = relay_retained_text(Some("after"), "before");
    let missing = relay_retained_text(None, "before");
    assert(matches && !changed && !missing); // checks relay_retained_text_rule with relay_readiness_retry::retained_text_checks_the_original_value in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

pub fn retry_preparation_requires_all_three_binding_inputs() {
    proof { reveal_strlit("a"); reveal_strlit("b"); reveal_strlit("digest"); }
    let allowed = relay_prepare_binding("a", "a", true, Some("digest"), "digest");
    let wrong_runtime = relay_prepare_binding("a", "b", true, Some("digest"), "digest");
    let wrong_pod = relay_prepare_binding("a", "a", false, Some("digest"), "digest");
    let no_digest = relay_prepare_binding("a", "a", true, None, "digest");
    assert(allowed && !wrong_runtime && !wrong_pod && !no_digest); // checks relay_prepare_binding_rule with relay_readiness_retry::retry_preparation_requires_all_three_binding_inputs in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

pub fn retry_needs_both_unreadable_marker_and_unavailable_result() {
    let eligible = relay_retry_outcome(Err::<u8, _>((17u8, RelayErrorKind::Unavailable)), Some(34u8));
    let refused = relay_retry_outcome(Err::<u8, _>((21u8, RelayErrorKind::Rejected)), Some(34u8));
    let no_marker = relay_retry_outcome(Err::<u8, _>((28u8, RelayErrorKind::Unavailable)), None::<u8>);
    let success = relay_retry_outcome(Ok::<_, (u8, RelayErrorKind)>(11u8), Some(34u8));
    assert(eligible == Ok((17u8, 34u8)) && refused == Err(Err(21u8)) && no_marker == Err(Err(28u8)) && success == Err(Ok(11u8))); // checks relay_retry_outcome_rule with relay_readiness_retry::retry_needs_both_unreadable_marker_and_unavailable_result in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

pub fn retry_start_must_precede_the_deadline_strictly() {
    let earlier = relay_retry_before_deadline(250, Some(251));
    let equal = relay_retry_before_deadline(250, Some(250));
    let passed = relay_retry_before_deadline(250, None);
    assert(earlier && !equal && !passed); // checks relay_retry_before_deadline_rule with relay_readiness_retry::retry_start_must_precede_the_deadline_strictly in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

pub fn trace_preserves_marker_priority_and_original_error_labels() {
    proof {
        reveal_strlit("unreadable"); reveal_strlit("invalid"); reveal_strlit("unavailable");
        reveal_strlit("capacity"); reveal_strlit("rejected");
    }
    let unreadable = relay_trace_outcome(Some(RelayMarkerKind::Unreadable), Some(RelayErrorKind::Rejected));
    let invalid = relay_trace_outcome(Some(RelayMarkerKind::Invalid), None);
    let ready = relay_trace_outcome(Some(RelayMarkerKind::Ready), None);
    let silent = relay_trace_outcome(None, None);
    let rejected = relay_trace_outcome(None, Some(RelayErrorKind::Rejected));
    let unavailable = relay_trace_outcome(Some(RelayMarkerKind::Ready), Some(RelayErrorKind::Unavailable));
    let capacity = relay_trace_outcome(None, Some(RelayErrorKind::Capacity));
    assert(matches!(unreadable, RelayTraceOutcome::Open(text) if text@ == "unreadable"@) && matches!(invalid, RelayTraceOutcome::Open(text) if text@ == "invalid"@) && ready is MarkerReady && silent is Silent && matches!(rejected, RelayTraceOutcome::Open(text) if text@ == "rejected"@) && matches!(unavailable, RelayTraceOutcome::Open(text) if text@ == "unavailable"@) && matches!(capacity, RelayTraceOutcome::Open(text) if text@ == "capacity"@)); // checks relay_trace_outcome_rule with relay_readiness_retry::trace_preserves_marker_priority_and_original_error_labels in relay_readiness_retry::relay_retry_preserves_original_error_and_deadlines
}

}
