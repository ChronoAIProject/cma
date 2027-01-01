//! Ordered read fences and admission for bounded immutable Observation pages.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_cache_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationReadiness {
    Refused,
    InspectSecond,
    Available,
}

// Rule — The second readiness sample is reached only after the first succeeds.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_readiness_rule(first, second, result)
))]
pub fn observation_readiness(first: bool, second: Option<bool>) -> ObservationReadiness {
    match (first, second) {
        (true, None) => ObservationReadiness::InspectSecond,
        (true, Some(true)) => ObservationReadiness::Available,
        _ => ObservationReadiness::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourcePageAdmission {
    Skip,
    InspectLease,
    InspectStore,
    Insert,
}

// Rule — A complete page fits both bounds before consulting the exact lane and Store readiness.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_page_admission_rule(bytes, limit, entries, live, ready, result)
))]
pub fn observation_page_admission(
    bytes: usize,
    limit: usize,
    entries: usize,
    live: Option<bool>,
    ready: Option<bool>,
) -> SourcePageAdmission {
    if bytes > limit || entries > 201 {
        return SourcePageAdmission::Skip;
    }
    match (live, ready) {
        (None, _) => SourcePageAdmission::InspectLease,
        (Some(true), None) => SourcePageAdmission::InspectStore,
        (Some(true), Some(true)) => SourcePageAdmission::Insert,
        _ => SourcePageAdmission::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservationOutputAdmission {
    Skip,
    InspectLease,
    InspectStore,
    Encode,
    Insert,
}

// Rule — A serialized window must fit before the lease and Store are sampled.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_window_admission_rule(bytes, limit, live, ready, result)
))]
pub fn observation_window_admission(
    bytes: usize,
    limit: usize,
    live: Option<bool>,
    ready: Option<bool>,
) -> ObservationOutputAdmission {
    if bytes > limit {
        return ObservationOutputAdmission::Skip;
    }
    match (live, ready) {
        (None, _) => ObservationOutputAdmission::InspectLease,
        (Some(true), None) => ObservationOutputAdmission::InspectStore,
        (Some(true), Some(true)) => ObservationOutputAdmission::Insert,
        _ => ObservationOutputAdmission::Skip,
    }
}

// Rule — Encode a memo only after reading the live lease and ready Store, then apply the byte limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures observation_memo_admission_rule(live, ready, bytes, limit, result)
))]
pub fn observation_memo_admission(
    live: bool,
    ready: Option<bool>,
    bytes: Option<usize>,
    limit: usize,
) -> ObservationOutputAdmission {
    match (live, ready, bytes) {
        (true, None, _) => ObservationOutputAdmission::InspectStore,
        (true, Some(true), None) => ObservationOutputAdmission::Encode,
        (true, Some(true), Some(bytes)) if bytes <= limit => ObservationOutputAdmission::Insert,
        _ => ObservationOutputAdmission::Skip,
    }
}
