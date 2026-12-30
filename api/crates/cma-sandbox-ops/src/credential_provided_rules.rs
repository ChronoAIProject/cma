//! Duplicate replay authority for supplied Sandbox credentials.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_provided_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SuppliedIdentity<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub supplied_hash: Option<&'a str>,
    pub grant_fingerprint: &'a str,
    pub bearer: &'a str,
}

// Rule — A duplicate write is a successful replay only if both records have the same supplied source hash, Sandbox, owner, scope fingerprint and bearer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supplied_replay_matches_rule(expected, observed, result)))]
pub fn supplied_replay_matches(
    expected: SuppliedIdentity<'_>,
    observed: SuppliedIdentity<'_>,
) -> bool {
    match (expected.supplied_hash, observed.supplied_hash) {
        (Some(expected_hash), Some(observed_hash)) => {
            expected.sandbox == observed.sandbox
                && expected.owner == observed.owner
                && expected_hash == observed_hash
                && expected.grant_fingerprint == observed.grant_fingerprint
                && expected.bearer == observed.bearer
        }
        _ => false,
    }
}
