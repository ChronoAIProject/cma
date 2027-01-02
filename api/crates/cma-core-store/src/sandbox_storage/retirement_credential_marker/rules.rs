//! Stored credential issuance evidence required before retiring a Sandbox.

use cma_sandbox_domain::lease::{LeaseObservation, MajorOpKind};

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

/// Rule — Decode a stored lease only when the field exists and is not BSON null.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures retirement_mint_retained_value_rule(raw, lease)))]
pub fn retirement_mint_retained_value<T>(raw: Option<(bool, T)>) -> Option<T> {
    match raw {
        Some((is_null, value)) if !is_null => Some(value),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetirementMintPredecessor {
    pub write_fence: u64,
    pub origin_matches: bool,
}

/// Rule — Only the original Provision or ClaimPrepared lease can supply mint custody.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures retirement_mint_predecessor_rule(current, operation, fence, plan)))]
pub fn retirement_mint_predecessor(
    current: Option<LeaseObservation<'_>>,
    operation: &str,
    fence: u64,
) -> RetirementMintPredecessor {
    if let Some(current) = current {
        if current.id == operation
            && matches!(current.kind, MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox)
        {
            return RetirementMintPredecessor {
                write_fence: current.fence,
                origin_matches: current.origin == fence,
            };
        }
    }
    RetirementMintPredecessor { write_fence: fence, origin_matches: false }
}

/// Rule — Check the original debt key before reaching the payload decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures retirement_mint_reads_payload_rule(expected, key, read)))]
pub fn retirement_mint_reads_payload(expected: &str, key: &str) -> bool {
    expected == key
}

/// Rule — Admit the exact mint key and retain preparation only on the matching origin.
#[cfg_attr(verus_keep_ghost, verus_spec(prepared => ensures retirement_mint_payload_rule(stored, expected, origin_matches, prepared_document, prepared)))]
pub fn retirement_mint_payload(
    stored: Option<&str>,
    expected: &str,
    origin_matches: bool,
    prepared_document: bool,
) -> Option<bool> {
    match stored {
        Some(key) if key == expected => Some(origin_matches && prepared_document),
        _ => None,
    }
}
