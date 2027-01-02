//! Bind an observed Home dispatch marker to the original recorded values.

use super::provision_store_rules::ColdHomeMarker;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_home_marker_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ColdHomeMarkerIdentity<'a> {
    pub operation: &'a str,
    pub originating_fence: i64,
    pub allocation: &'a str,
    pub runtime_generation: i64,
    pub request_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ObservedColdHomeMarker<'a> {
    pub identity: ColdHomeMarkerIdentity<'a>,
    pub fields: usize,
    pub single_send: Option<bool>,
}

/// The full original marker distinguishes legacy and single-send custody.
/// Any extra field or differing identity invalidates the stored observation.
#[cfg_attr(verus_keep_ghost, verus_spec(marker =>
    ensures cold_home_marker_result(expected, observed, marker),
))]
pub fn cold_home_marker(
    expected: &ColdHomeMarkerIdentity<'_>,
    observed: &ObservedColdHomeMarker<'_>,
) -> ColdHomeMarker {
    let actual = &observed.identity;
    if actual.operation != expected.operation
        || actual.originating_fence != expected.originating_fence
        || actual.allocation != expected.allocation
        || actual.runtime_generation != expected.runtime_generation
        || actual.request_digest != expected.request_digest
    {
        return ColdHomeMarker::Other;
    }
    match (observed.fields, observed.single_send) {
        (5, None) => ColdHomeMarker::Legacy,
        (6, Some(true)) => ColdHomeMarker::SingleSend,
        _ => ColdHomeMarker::Other,
    }
}
