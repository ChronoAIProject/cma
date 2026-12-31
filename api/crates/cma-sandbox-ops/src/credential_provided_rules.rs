//! Admission and duplicate replay authority for supplied Sandbox credentials.

use crate::credential_material::CredentialCustodyError;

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuppliedInsert {
    Stored,
    Readback,
    Unavailable,
}

// Rule — Only a duplicate insert requires reading the retained supplied credential.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures supplied_insert_rule(result, route)))]
pub fn supplied_insert_route(result: Result<(), CredentialCustodyError>) -> SuppliedInsert {
    match result {
        Ok(()) => SuppliedInsert::Stored,
        Err(CredentialCustodyError::Duplicate) => SuppliedInsert::Readback,
        Err(CredentialCustodyError::Unavailable(_) | CredentialCustodyError::Corrupt(_)) => {
            SuppliedInsert::Unavailable
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum SuppliedReadback<T> {
    Present(T),
    Missing,
    Unavailable,
}

// Rule — Preserve the original stored material and distinguish missing custody from a failed read.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures supplied_readback_rule(result, route)))]
pub fn supplied_readback_route<T>(
    result: Result<Option<T>, CredentialCustodyError>,
) -> SuppliedReadback<T> {
    match result {
        Ok(Some(material)) => SuppliedReadback::Present(material),
        Ok(None) => SuppliedReadback::Missing,
        Err(_) => SuppliedReadback::Unavailable,
    }
}

// Rule — Carry the exact observed input forward, or return the refusal for the missing input.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures require_material_input_rule(observed, missing, result)))]
pub fn require_material_input<T, E>(observed: Option<T>, missing: E) -> Result<T, E> {
    match observed {
        Some(input) => Ok(input),
        None => Err(missing),
    }
}
