use cma_sandbox_contract::native_authority::{same_claim_fields, ClaimField};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_status_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_status_home_rule(home, result)))]
pub fn runtime_status_home<T>(home: Option<T>) -> Result<T, ()> {
    match home {
        Some(home) => Ok(home),
        None => Err(()),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_status_recheck_rule(exact, state, result)))]
pub fn runtime_status_recheck<T>(exact: bool, state: T) -> Option<T> {
    if exact {
        Some(state)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == prepared_status_scope_rule(requested, retained)))]
pub fn prepared_status_scope(requested: (&str, u64), retained: (&str, u64)) -> bool {
    requested.0 == retained.0 && requested.1 == retained.1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AdoptedRuntimeFields<'a> {
    pub own_credential: bool,
    pub home_directory: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub image: &'a str,
    pub spec: &'a str,
    pub contract: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == adopted_runtime_fields_match_rule(expected, observed)))]
pub fn adopted_runtime_fields_match(
    expected: AdoptedRuntimeFields<'_>,
    observed: AdoptedRuntimeFields<'_>,
) -> bool {
    observed.own_credential == expected.own_credential
        && observed.home_directory == expected.home_directory
        && observed.sandbox == expected.sandbox
        && observed.generation == expected.generation
        && observed.image == expected.image
        && observed.spec == expected.spec
        && observed.contract == expected.contract
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == adopted_runtime_matches_rule(expected, observed)))]
pub fn adopted_runtime_matches(
    expected: (AdoptedRuntimeFields<'_>, &[ClaimField<'_>]),
    observed: Option<(AdoptedRuntimeFields<'_>, &[ClaimField<'_>])>,
) -> bool {
    match observed {
        None => false,
        Some(observed) => adopted_runtime_fields_match(expected.0, observed.0)
            && same_claim_fields(expected.1, observed.1),
    }
}
