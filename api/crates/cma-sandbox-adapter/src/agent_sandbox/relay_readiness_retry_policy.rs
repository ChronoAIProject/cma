//! Decisions over the original initial RuntimeStatus relay observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("relay_readiness_retry_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RelayErrorKind {
    Unavailable,
    Rejected,
    Capacity,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RelayMarkerKind {
    Ready,
    Unreadable,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RelayTraceOutcome {
    Silent,
    MarkerReady,
    Open(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_bind_scope_rule(initial, owner_present, result)))]
pub fn relay_bind_scope<T>(initial: Option<T>, owner_present: bool) -> Option<T> {
    if owner_present {
        None
    } else {
        initial
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_retained_text_rule(observed, retained, result)))]
pub fn relay_retained_text(observed: Option<&str>, retained: &str) -> bool {
    matches!(observed, Some(value) if value == retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_prepare_binding_rule(observed_runtime, retained_runtime, same_pod, observed_digest, retained_digest, result)))]
pub fn relay_prepare_binding(
    observed_runtime: &str,
    retained_runtime: &str,
    same_pod: bool,
    observed_digest: Option<&str>,
    retained_digest: &str,
) -> bool {
    observed_runtime == retained_runtime
        && same_pod
        && relay_retained_text(observed_digest, retained_digest)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_retry_outcome_rule(observed, unreadable, result)))]
pub fn relay_retry_outcome<T, E, D>(
    observed: Result<T, (E, RelayErrorKind)>,
    unreadable: Option<D>,
) -> Result<(E, D), Result<T, E>> {
    match (observed, unreadable) {
        (Err((error, RelayErrorKind::Unavailable)), Some(evidence)) => Ok((error, evidence)),
        (Ok(stream), _) => Err(Ok(stream)),
        (Err((error, _)), _) => Err(Err(error)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_retry_before_deadline_rule(delay_nanos, remaining_nanos, result)))]
pub fn relay_retry_before_deadline(delay_nanos: u128, remaining_nanos: Option<u128>) -> bool {
    matches!(remaining_nanos, Some(remaining) if delay_nanos < remaining)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures relay_trace_outcome_rule(marker, error, result)))]
pub fn relay_trace_outcome(
    marker: Option<RelayMarkerKind>,
    error: Option<RelayErrorKind>,
) -> RelayTraceOutcome {
    match (marker, error) {
        (Some(RelayMarkerKind::Ready), None) => RelayTraceOutcome::MarkerReady,
        (Some(RelayMarkerKind::Unreadable), _) => RelayTraceOutcome::Open("unreadable"),
        (Some(RelayMarkerKind::Invalid), _) => RelayTraceOutcome::Open("invalid"),
        (_, Some(RelayErrorKind::Rejected)) => RelayTraceOutcome::Open("rejected"),
        (_, Some(RelayErrorKind::Capacity)) => RelayTraceOutcome::Open("capacity"),
        (_, Some(_)) => RelayTraceOutcome::Open("unavailable"),
        (None, None) => RelayTraceOutcome::Silent,
    }
}
