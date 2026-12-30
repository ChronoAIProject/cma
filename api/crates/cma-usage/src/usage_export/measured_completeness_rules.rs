use super::{
    completeness_rules::retained_text_matches, measured_preparation_rules::measured_input_identity,
    EvidenceError,
};
use crate::{
    completeness_contract::Coverage,
    range::Range,
    sandbox_metrics::{BindingKind, ProofStatus},
    sandbox_usage_evidence::MeasuredQuality,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_completeness_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredCompletenessSubject<'a> {
    pub epoch: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_completeness_subject_rule(retained, expected, result)
))]
pub fn measured_completeness_subject(
    retained: MeasuredCompletenessSubject<'_>,
    expected: MeasuredCompletenessSubject<'_>,
) -> bool {
    measured_input_identity(
        [retained.epoch, retained.owner, retained.sandbox],
        [expected.epoch, expected.owner, expected.sandbox],
    )
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_newer_mapping_hold_rule(held, retained, candidate, result)
))]
pub fn measured_newer_mapping_hold(held: bool, retained: Option<u64>, candidate: i64) -> bool {
    if !held {
        return false;
    }
    let threshold = if candidate < 0 {
        (u64::MAX as i128 + 1 + candidate as i128) as u64
    } else {
        candidate as u64
    };
    match retained {
        Some(revision) => revision > threshold,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_contribution_coverage_rule(quality, quantity, result)
))]
pub fn measured_contribution_coverage(
    quality: MeasuredQuality,
    quantity: Option<&str>,
) -> Coverage {
    match quality {
        MeasuredQuality::Observed if retained_text_matches(quantity, "0") => Coverage::ObservedZero,
        MeasuredQuality::Observed => Coverage::Observed,
        MeasuredQuality::Partial => Coverage::Partial,
        MeasuredQuality::Missing => Coverage::Missing,
        MeasuredQuality::Estimated => Coverage::Estimated,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_contribution_binding_rule(actual_kind, expected_kind, binding, expected, result)
))]
pub fn measured_contribution_binding(
    actual_kind: BindingKind,
    expected_kind: BindingKind,
    binding: (&str, &str),
    expected: (&str, &str),
) -> bool {
    matches!(
        (actual_kind, expected_kind),
        (BindingKind::Compute, BindingKind::Compute) | (BindingKind::Home, BindingKind::Home)
    ) && retained_text_matches(Some(binding.0), expected.0)
        && retained_text_matches(Some(binding.1), expected.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_contribution_support_rule(status, range, bucket, result)
))]
pub fn measured_contribution_support(
    status: ProofStatus,
    range: Range,
    bucket: Range,
) -> Option<Range> {
    if matches!(status, ProofStatus::Verified) {
        let clipped = range.intersect(bucket);
        if clipped.from < clipped.to {
            return Some(clipped);
        }
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredHoldCoordinates<'a> {
    pub reason: &'a str,
    pub mapping_revision: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_hold_coordinates_rule(reason, mapping_revision, result)
))]
pub fn measured_hold_coordinates(
    reason: Option<&str>,
    mapping_revision: i64,
) -> Result<Option<MeasuredHoldCoordinates<'_>>, EvidenceError> {
    let Some(reason) = reason else {
        return Ok(None);
    };
    let mapping_revision = u64::try_from(mapping_revision).map_err(|_| EvidenceError::Corrupt)?;
    Ok(Some(MeasuredHoldCoordinates {
        reason,
        mapping_revision,
    }))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct MeasuredStatementCoordinates<'a> {
    pub mapping_revision: u64,
    pub previous_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    measured_statement_coordinates_rule(mapping_revision, previous_digest, result)
))]
pub fn measured_statement_coordinates(
    mapping_revision: i64,
    previous_digest: Option<&str>,
) -> Result<MeasuredStatementCoordinates<'_>, EvidenceError> {
    let mapping_revision = u64::try_from(mapping_revision).map_err(|_| EvidenceError::Corrupt)?;
    let previous_digest = previous_digest.ok_or(EvidenceError::Corrupt)?;
    Ok(MeasuredStatementCoordinates {
        mapping_revision,
        previous_digest,
    })
}
