use cma_sandbox_contract::native_authority::{same_claim_fields, ClaimField};

use super::runtime_status_policy::{adopted_runtime_matches, AdoptedRuntimeFields};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("hydration_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == hydration_publication_rule(candidate, current)))]
pub fn hydration_publication_allowed(
    candidate: (AdoptedRuntimeFields<'_>, &[ClaimField<'_>]),
    current: Option<(AdoptedRuntimeFields<'_>, &[ClaimField<'_>])>,
) -> bool {
    let Some(current) = current else {
        return true;
    };
    if current.0.generation == candidate.0.generation {
        return adopted_runtime_matches(candidate, Some(current));
    }
    current.0.generation < candidate.0.generation
        && current.0.sandbox == candidate.0.sandbox
        && current.0.own_credential == candidate.0.own_credential
        && current.0.home_directory == candidate.0.home_directory
        && same_claim_fields(current.1, candidate.1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == keep_publication_fence_rule(strong_count)))]
pub fn keep_publication_fence(strong_count: usize) -> bool {
    strong_count > 0
}
