//! Decide how to validate a borrowed permission request ID.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_correlation_plan_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PermissionCallPlan<Id> {
    Missing,
    ValidateThenClone(Id),
    CloneThenValidate(Id),
}

/// Preserve the original ID and reject oversized bounded calls before copying them.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures permission_call_plan_rule(observed, bounded, plan),
))]
pub fn permission_call_plan<Id>(observed: Option<Id>, bounded: bool) -> PermissionCallPlan<Id> {
    match observed {
        None => PermissionCallPlan::Missing,
        Some(id) if bounded => PermissionCallPlan::ValidateThenClone(id),
        Some(id) => PermissionCallPlan::CloneThenValidate(id),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallValue<Id> {
    StringOrNumber(Id),
    Other(Id),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum CallValidation<Id> {
    Legacy(Id),
    Bounded(Id),
    Refuse,
}

/// Only a JSON string or number may reach the bounded serializer.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures call_validation_rule(observed, bounded, plan),
))]
pub fn call_validation_plan<Id>(observed: CallValue<Id>, bounded: bool) -> CallValidation<Id> {
    match (observed, bounded) {
        (CallValue::StringOrNumber(id) | CallValue::Other(id), false) => CallValidation::Legacy(id),
        (CallValue::StringOrNumber(id), true) => CallValidation::Bounded(id),
        (CallValue::Other(_), true) => CallValidation::Refuse,
    }
}
