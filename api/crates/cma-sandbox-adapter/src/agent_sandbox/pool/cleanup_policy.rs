//! The retained Claim, member and PVC evidence that bounds native cleanup.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("cleanup_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimCapture {
    Keep,
    Replace,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberCapture {
    Keep,
    Capture,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeRoute {
    Native,
    Retained,
    Owned,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_plan_bound_rule(recorded, members, result)))]
pub fn cleanup_plan_bound(recorded: bool, members: usize) -> bool {
    members <= 16 && (recorded || members == 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_unique_members_rule(members, unique, result)))]
pub fn cleanup_unique_members(members: usize, unique: usize) -> bool {
    members == unique
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_name_rule(observed, expected, result)))]
pub fn cleanup_name_matches(observed: &str, expected: &str) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_first_named_member_rule(names@, expected, result)))]
pub fn cleanup_first_named_member(names: &[&str], expected: &str) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names.len(), cleanup_names_exclude_prefix(names@, expected, index as int),
        decreases names.len() - index,
    ))]
    while index < names.len() {
        if cleanup_name_matches(names[index], expected) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupCause<Guard> {
    Reclamation,
    PermanentRelease,
    CreateRollback(Guard),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupParentEffects<Guard> {
    StopPods,
    Delete(Option<Guard>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_parent_effects_rule(cause, result)))]
pub fn cleanup_parent_effects<Guard>(cause: CleanupCause<Guard>) -> CleanupParentEffects<Guard> {
    match cause {
        CleanupCause::PermanentRelease => CleanupParentEffects::StopPods,
        CleanupCause::Reclamation => CleanupParentEffects::Delete(None),
        CleanupCause::CreateRollback(guard) => CleanupParentEffects::Delete(Some(guard)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupPlanStage {
    BeforeDelete,
    AfterDelete,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_replan_rule(stage, unchanged, result)))]
pub fn cleanup_replan_pending(stage: CleanupPlanStage, unchanged: bool) -> Option<&'static str> {
    if unchanged {
        return None;
    }
    match stage {
        CleanupPlanStage::BeforeDelete => Some("native cleanup identities must be persisted first"),
        CleanupPlanStage::AfterDelete => Some("native cleanup discovered another member"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupParentObservation {
    Claim(bool),
    Members(usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_parent_pending_rule(observed, result)))]
pub fn cleanup_parent_pending(observed: CleanupParentObservation) -> Option<&'static str> {
    match observed {
        CleanupParentObservation::Claim(true) => Some("native claim deletion remains pending"),
        CleanupParentObservation::Members(remaining) if remaining > 0 => {
            Some("native member deletion remains pending")
        }
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_recorded_uid_rule(observed, recorded, result)))]
pub fn cleanup_recorded_uid(observed: Option<&str>, recorded: Option<&str>) -> bool {
    matches!((observed, recorded), (Some(actual), Some(original)) if actual == original)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_claim_capture_rule(recorded, observed, result)))]
pub fn claim_capture_route(
    recorded: Option<(&str, Option<&str>)>,
    observed: (&str, Option<&str>),
) -> ClaimCapture {
    let Some((uid, member)) = recorded else {
        return ClaimCapture::Replace;
    };
    if uid != observed.0
        || matches!(member, Some(member) if !matches!(observed.1, Some(actual) if actual == member))
    {
        ClaimCapture::Refuse
    } else if member.is_none() && observed.1.is_some() {
        ClaimCapture::Replace
    } else {
        ClaimCapture::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_member_capture_rule(recorded, observed, result)))]
pub fn cleanup_member_capture(
    recorded: (&str, Option<&str>),
    observed: (&str, Option<&str>),
) -> MemberCapture {
    if recorded.0 != observed.0
        || matches!((recorded.1, observed.1), (Some(original), Some(actual)) if original != actual)
    {
        MemberCapture::Refuse
    } else if recorded.1.is_none() {
        MemberCapture::Capture
    } else {
        MemberCapture::Keep
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_volume_replaced_rule(recorded, observed, result)))]
pub fn cleanup_volume_replaced(recorded: Option<&str>, observed: &str) -> bool {
    matches!(recorded, Some(original) if original != observed)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_volume_route_rule(native, owner_count, result)))]
pub fn cleanup_owned_volume_route(native: bool, owner_count: usize) -> VolumeRoute {
    if native {
        VolumeRoute::Native
    } else if owner_count == 0 {
        VolumeRoute::Retained
    } else {
        VolumeRoute::Owned
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_retained_identity_rule(observed, expected, result)))]
pub fn retained_volume_identity(
    observed: (&str, &str, Option<&str>),
    expected: (&str, &str, &str),
) -> bool {
    observed.0 == expected.0
        && observed.1 == expected.1
        && cleanup_recorded_uid(observed.2, Some(expected.2))
}
