//! Typed observations of the original Home dispatch BSON marker.

use super::cold_home_marker_rules::{
    cold_home_marker, ColdHomeMarkerIdentity, ObservedColdHomeMarker,
};
use super::provision_store_rules::ColdHomeMarker;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cold_home_marker_observation_spec.rs");

/// Rule — Only five successfully decoded original marker fields form its identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_marker_fields_result(operation, originating_fence, allocation, runtime_generation, request_digest, result)))]
pub fn cold_home_marker_fields<'a, E>(
    operation: Result<&'a str, E>,
    originating_fence: Result<i64, E>,
    allocation: Result<&'a str, E>,
    runtime_generation: Result<i64, E>,
    request_digest: Result<&'a str, E>,
) -> Option<ColdHomeMarkerIdentity<'a>> {
    let (
        Ok(operation),
        Ok(originating_fence),
        Ok(allocation),
        Ok(runtime_generation),
        Ok(request_digest),
    ) = (
        operation,
        originating_fence,
        allocation,
        runtime_generation,
        request_digest,
    )
    else {
        return None;
    };
    Some(ColdHomeMarkerIdentity {
        operation,
        originating_fence,
        allocation,
        runtime_generation,
        request_digest,
    })
}

/// Rule — Refuse malformed marker identities or a non-Boolean single-send field before the exact marker comparison.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cold_home_marker_observation_result(expected, retained, fields, single_send, result)))]
pub fn cold_home_marker_observation(
    expected: Option<ColdHomeMarkerIdentity<'_>>,
    retained: Option<ColdHomeMarkerIdentity<'_>>,
    fields: usize,
    single_send: Option<Result<bool, ()>>,
) -> ColdHomeMarker {
    let (Some(expected), Some(identity)) = (expected, retained) else {
        return ColdHomeMarker::Other;
    };
    let single_send = match single_send {
        None => None,
        Some(Ok(value)) => Some(value),
        Some(Err(())) => return ColdHomeMarker::Other,
    };
    cold_home_marker(
        &expected,
        &ObservedColdHomeMarker {
            identity,
            fields,
            single_send,
        },
    )
}
