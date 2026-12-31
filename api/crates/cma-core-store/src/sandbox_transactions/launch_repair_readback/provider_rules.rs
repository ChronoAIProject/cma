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
