use super::{contract::allocated_sequence, EvidenceError};
use crate::range::Range;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_publication_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revision_rule(previous, result)))]
pub fn measured_revision(previous: Option<u64>) -> Result<u64, EvidenceError> {
    allocated_sequence(previous.unwrap_or(0), 0, 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    publication_hold_rule(prior, attribution_conflict, resource_changed, result)
))]
pub fn publication_hold(
    prior: Option<&str>,
    attribution_conflict: bool,
    resource_changed: bool,
) -> Option<&str> {
    if resource_changed {
        Some("immutable_resource_conflict")
    } else if prior.is_some() {
        prior
    } else if attribution_conflict {
        Some("physical_attribution_conflict")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manifest_size_rule(bytes, result)))]
pub fn manifest_size_allowed(bytes: usize) -> bool {
    bytes <= 4 * 1024 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RefreshDecision {
    First,
    MissingSource,
    CompareEvidence,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    refresh_decision_rule(predecessor, previous_evidence, complete, frozen, result)
))]
pub fn refresh_decision(
    predecessor: bool,
    previous_evidence: bool,
    complete: bool,
    frozen: bool,
) -> Result<RefreshDecision, EvidenceError> {
    if !predecessor {
        Ok(RefreshDecision::First)
    } else if !previous_evidence {
        Err(EvidenceError::Corrupt)
    } else if !complete {
        Ok(RefreshDecision::MissingSource)
    } else if !frozen {
        Err(EvidenceError::Corrupt)
    } else {
        Ok(RefreshDecision::CompareEvidence)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retained_manifest_rule(version, unheld, minute, retained_minute, fact_minute, identity, result)
))]
pub fn retained_manifest_matches(
    version: u8,
    unheld: bool,
    minute: u64,
    retained_minute: u64,
    fact_minute: u64,
    identity: [bool; 8],
) -> bool {
    version == 1
        && unheld
        && minute == retained_minute
        && minute == fact_minute
        && identity[0]
        && identity[1]
        && identity[2]
        && identity[3]
        && identity[4]
        && identity[5]
        && identity[6]
        && identity[7]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    metric_refresh_rule(old_coverage, new_coverage, had_quantity, still_proved, result)
))]
pub fn metric_retains_evidence(
    old_coverage: u128,
    new_coverage: u128,
    had_quantity: bool,
    still_proved: bool,
) -> bool {
    old_coverage <= new_coverage && (!had_quantity || still_proved)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    binding_revocation_rule(assignment_matches, previous, new, unattributed, result)
))]
pub fn binding_revokes_evidence(
    assignment_matches: bool,
    previous: u64,
    new: u64,
    unattributed: bool,
) -> bool {
    assignment_matches && new > previous && unattributed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    bridge_bounds_rule(original, proof, result)
))]
pub fn bridge_bounds(original: Range, proof: Range) -> Range {
    original.intersect(proof)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    extend_support_rule(covered_to, interval, result)
))]
pub fn extend_support(covered_to: u64, interval: Range) -> Option<u64> {
    if interval.from > covered_to {
        None
    } else {
        Some(covered_to.max(interval.to))
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires minute <= u64::MAX - 180
    ensures observation_range_rule(minute, result)
))]
pub fn observation_range(minute: u64) -> Range {
    Range {
        from: minute.saturating_sub(120),
        to: minute + 180,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingBridgeAction {
    KeepForeign,
    WithdrawAttribution,
    UseSegments,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    binding_bridge_rule(sandbox_matches, owner_matches, bridge_found, result)
))]
pub fn binding_bridge_action(
    sandbox_matches: bool,
    owner_matches: bool,
    bridge_found: bool,
) -> BindingBridgeAction {
    if !sandbox_matches || !owner_matches {
        BindingBridgeAction::KeepForeign
    } else if !bridge_found {
        BindingBridgeAction::WithdrawAttribution
    } else {
        BindingBridgeAction::UseSegments
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures assignment_matches_rule(fields, result)))]
pub fn assignment_matches(fields: [bool; 14]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(), forall |i: int| 0 <= i < index ==> #[trigger] fields@[i],
        decreases fields.len() - index
    ))]
    while index < fields.len() {
        if !fields[index] {
            return false;
        }
        index += 1;
    }
    true
}
