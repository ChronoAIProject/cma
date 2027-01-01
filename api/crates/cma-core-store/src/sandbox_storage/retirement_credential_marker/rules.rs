//! Stored credential issuance evidence required before retiring a Sandbox.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IssuanceMarker {
    Missing,
    Int32(i32),
    Int64(i64),
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IssuanceMarkerDecision {
    Allow,
    MissingOriginalIntent,
    InvalidFence,
}

/// Require original intent for a positive Int64 issuance fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_marker_rule(marker, accounted, result)))]
pub fn validate_marker(marker: IssuanceMarker, accounted: bool) -> IssuanceMarkerDecision {
    match marker {
        IssuanceMarker::Missing | IssuanceMarker::Int32(0) | IssuanceMarker::Int64(0) => {
            IssuanceMarkerDecision::Allow
        }
        IssuanceMarker::Int64(fence) if fence > 0 => {
            if accounted {
                IssuanceMarkerDecision::Allow
            } else {
                IssuanceMarkerDecision::MissingOriginalIntent
            }
        }
        _ => IssuanceMarkerDecision::InvalidFence,
    }
}

/// Return the original exact refusal string for the issuance observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures issuance_marker_result_rule(marker, accounted, result)))]
pub fn require_original_issuance(
    marker: IssuanceMarker,
    accounted: bool,
) -> Result<(), &'static str> {
    match validate_marker(marker, accounted) {
        IssuanceMarkerDecision::Allow => Ok(()),
        IssuanceMarkerDecision::MissingOriginalIntent => {
            Err("retirement credential issuance fence has no original intent")
        }
        IssuanceMarkerDecision::InvalidFence => Err("invalid retirement credential issuance fence"),
    }
}
