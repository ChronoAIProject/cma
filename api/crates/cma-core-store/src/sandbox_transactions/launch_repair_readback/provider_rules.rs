use cma_runtime_wire::has_non_whitespace;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LaunchClaimIdentity<'a> {
    pub name: &'a str,
    pub uid: &'a str,
    pub sandbox: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchAuthority<Authority, Claim> {
    Unclaimed,
    Claimed(Authority, Claim),
    Refused,
}

/// Rule — A Home without native authority must not name a pool. A Home with native authority must retain its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures launch_authority_rule(authority, native_pool, claim, route)))]
pub fn launch_authority<Authority, Claim>(
    authority: Option<Authority>,
    native_pool: bool,
    claim: Option<Claim>,
) -> LaunchAuthority<Authority, Claim> {
    match (authority, claim) {
        (Some(authority), Some(claim)) => LaunchAuthority::Claimed(authority, claim),
        (None, _) if !native_pool => LaunchAuthority::Unclaimed,
        _ => LaunchAuthority::Refused,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LaunchPreviousTarget {
    Absent,
    Malformed,
    Foreign,
    Allocation { same_custody: bool },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchController {
    Unset,
    Retained,
    Corrupt,
    Refused,
}

/// Rule — An absent target sets no controller, an unreadable one is corrupt, and only an allocation under the same custody keeps its controller.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures launch_controller_rule(previous, route)))]
pub fn launch_controller(previous: LaunchPreviousTarget) -> LaunchController {
    match previous {
        LaunchPreviousTarget::Absent => LaunchController::Unset,
        LaunchPreviousTarget::Malformed => LaunchController::Corrupt,
        LaunchPreviousTarget::Allocation { same_custody: true } => LaunchController::Retained,
        LaunchPreviousTarget::Allocation {
            same_custody: false,
        }
        | LaunchPreviousTarget::Foreign => LaunchController::Refused,
    }
}

/// Rule — Require the original generation, claim identity and usable provider version.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures launch_claim_identity_rule(current_generation, claim_generation, claim, authority, resource_version, valid)))]
pub fn launch_claim_identity(
    current_generation: Option<u64>,
    claim_generation: u64,
    claim: &LaunchClaimIdentity<'_>,
    authority: &LaunchClaimIdentity<'_>,
    resource_version: &str,
) -> bool {
    let sandbox_matches = match (claim.sandbox, authority.sandbox) {
        (Some(claim), Some(authority)) => claim == authority,
        (None, None) => true,
        _ => false,
    };
    current_generation == Some(claim_generation)
        && claim.name == authority.name
        && claim.uid == authority.uid
        && sandbox_matches
        && has_non_whitespace(claim.uid)
        && has_non_whitespace(resource_version)
}

/// Rule — Reuse only the same allocation and any exact prior claim, with usable controller evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures launch_controller_identity_rule(expected, stored, claim, previous, controller, valid)))]
pub fn launch_controller_identity(
    expected: &str,
    stored: &str,
    claim: Option<(&str, &str)>,
    previous: Option<(&str, &str)>,
    controller: Option<(&str, &str)>,
) -> bool {
    if expected != stored {
        return false;
    }
    if let Some((uid, version)) = previous {
        if !matches!(claim, Some((current_uid, current_version)) if uid == current_uid && version == current_version)
        {
            return false;
        }
    }
    match controller {
        Some((uid, version)) => has_non_whitespace(uid) && has_non_whitespace(version),
        None => true,
    }
}

/// Rule — A retained claim counts only for the native request of its authority and with the identity recorded there.
#[cfg_attr(verus_keep_ghost, verus_spec(retained =>
    requires crate::rules::answers_one_result_for(same_request, requests.0, requests.1),
    ensures launch_claim_retained_rule(requests, same_request, current_generation, claim_generation, claim, authority, resource_version, retained)
))]
pub fn launch_claim_retained<R>(
    requests: (&R, &R),
    same_request: impl FnOnce(&R, &R) -> bool,
    current_generation: Option<u64>,
    claim_generation: u64,
    claim: &LaunchClaimIdentity<'_>,
    authority: &LaunchClaimIdentity<'_>,
    resource_version: &str,
) -> bool {
    same_request(requests.0, requests.1)
        && launch_claim_identity(
            current_generation,
            claim_generation,
            claim,
            authority,
            resource_version,
        )
}
