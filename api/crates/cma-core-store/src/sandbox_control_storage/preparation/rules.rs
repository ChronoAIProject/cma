#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationAvailability {
    pub queued: (&'static str, bool),
    pub either: &'static str,
    pub missing: (&'static str, &'static str, bool),
    pub expiry: (&'static str, &'static str, &'static str, &'static str),
}

/// A queued command can be prepared if it has no reservation or its reservation is due.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures preparation_available_rule(plan)))]
pub fn preparation_available() -> PreparationAvailability {
    PreparationAvailability {
        queued: ("queued", true),
        either: "$or",
        missing: ("preparation", "$exists", false),
        expiry: ("$expr", "$lte", "$preparation.until", "$$NOW"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationLease<'a> {
    pub set: &'static str,
    pub preparation: &'static str,
    pub attempt: (&'static str, &'static str, &'a str),
    pub expiry: (&'static str, &'static str, &'static str, i64),
}

/// Record the actual holder as data and compute its expiry from MongoDB's server clock.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures preparation_lease_rule(attempt, plan)))]
pub fn preparation_lease(attempt: &str) -> PreparationLease<'_> {
    PreparationLease {
        set: "$set",
        preparation: "preparation",
        attempt: ("attempt", "$literal", attempt),
        expiry: ("until", "$add", "$$NOW", 15_000),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PreparationClaim<'a> {
    pub command: (&'static str, &'a str),
    pub revision: (&'static str, i64),
    pub available: PreparationAvailability,
}

/// Acquire only the requested command's first queued revision.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures control_preparation_claim_rule(command, plan)))]
pub fn preparation_claim(command: &str) -> PreparationClaim<'_> {
    PreparationClaim {
        command: ("_id", command),
        revision: ("revision", 1),
        available: preparation_available(),
    }
}

/// A renewal must confirm the exact holder's single matching row.
#[cfg_attr(verus_keep_ghost, verus_spec(confirmed => ensures control_preparation_renewal_rule(matched, confirmed)))]
pub fn preparation_renewal(matched: u64) -> bool {
    matched == 1
}

/// Release only the reservation, leaving the command and its revision intact.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures preparation_release_rule(plan)))]
pub fn preparation_release() -> (&'static str, &'static str, &'static str) {
    ("$unset", "preparation", "")
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct HeldPreparation<'a> {
    pub command_id: &'a str,
    pub revision: i64,
    pub queued: bool,
    pub id_field: &'static str,
    pub revision_field: &'static str,
    pub queued_field: &'static str,
    pub attempt_field: &'static str,
    pub missing: (&'static str, &'static str, bool),
    pub expiry: (&'static str, &'static str, &'static str, &'static str),
    pub authority: PreparationAuthority<'a>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PreparationAuthority<'a> {
    Unreserved,
    LiveAttempt(&'a str),
}

/// Bind the original queued revision to either a live holder or an unreserved row.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_preparation_rule(command_id, attempt, held)))]
pub fn held_preparation<'a>(command_id: &'a str, attempt: Option<&'a str>) -> HeldPreparation<'a> {
    HeldPreparation {
        command_id,
        revision: 1,
        queued: true,
        id_field: "_id",
        revision_field: "revision",
        queued_field: "queued",
        attempt_field: "preparation.attempt",
        missing: ("preparation", "$exists", false),
        expiry: ("$expr", "$gt", "$preparation.until", "$$NOW"),
        authority: match attempt {
            Some(holder) => PreparationAuthority::LiveAttempt(holder),
            None => PreparationAuthority::Unreserved,
        },
    }
}
