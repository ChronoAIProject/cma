//! Decide who owns an accepted recovery and whether its result was recorded.
use crate::agent_capacity_recovery::accepted_owner::RecoveryOwner;
use cma_types::resource_access::ResourceOwner;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// No result was recorded for this request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Unrecorded;

// Rule — A person stays a person and an organization stays an organization, with the same subject.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_resource_owner_rule(owner, result)))]
pub fn recovery_owner(owner: &ResourceOwner) -> RecoveryOwner<'_> {
    match owner {
        ResourceOwner::Person { subject } => RecoveryOwner::Person(subject.as_str()),
        ResourceOwner::Organization { subject } => RecoveryOwner::Organization(subject.as_str()),
    }
}

// Rule — Only a recorded result is handed on, unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures recovery_recorded_result_rule(stored, result)))]
pub fn recorded_result<T>(stored: Option<T>) -> Result<T, Unrecorded> {
    match stored {
        Some(stored) => Ok(stored),
        None => Err(Unrecorded),
    }
}
