//! Decode retained Mint evidence for the Account erasure worker.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_custody_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures issuance_aggregate_rule(observed_owner, observed_revision, owner, revision, matches),
))]
pub fn issuance_aggregate_matches(
    observed_owner: Option<&str>,
    observed_revision: Option<i64>,
    owner: &str,
    revision: i64,
) -> bool {
    observed_owner == Some(owner) && observed_revision == Some(revision)
}

#[cfg_attr(verus_keep_ghost, verus_spec(marked => ensures issuance_fence_rule(observed, marked)))]
pub fn issuance_fence(observed: Option<Result<i64, ()>>) -> Option<bool> {
    match observed {
        None => Some(false),
        Some(Ok(fence)) if fence >= 0 => Some(fence > 0),
        Some(Ok(_)) | Some(Err(())) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CanonicalMint<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum MintObservation<'a> {
    Absent,
    Unreadable,
    Read(CanonicalMint<'a>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum MintRetention<'a> {
    None,
    MissingProof,
    Operation(&'a str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    ensures retained_mint_rule(sandbox, owner, marked, observation, retained),
))]
pub fn retained_mint<'a>(
    sandbox: &str,
    owner: &str,
    marked: bool,
    observation: MintObservation<'a>,
) -> MintRetention<'a> {
    match observation {
        MintObservation::Absent if !marked => MintRetention::None,
        MintObservation::Read(mint) if mint.sandbox == sandbox && mint.owner == owner => {
            MintRetention::Operation(mint.operation)
        }
        MintObservation::Absent | MintObservation::Unreadable | MintObservation::Read(_) => {
            MintRetention::MissingProof
        }
    }
}
