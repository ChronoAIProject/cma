//! Establish which retained managed credentials may supply a late revocation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("late_key_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(lookup =>
    ensures erasure_late_credential_lookup_rule(managed, current, pending, revoke_debt, lookup),
))]
pub fn look_for_late_issuance(
    managed: bool,
    current: bool,
    pending: bool,
    revoke_debt: bool,
) -> bool {
    managed && !current && !pending && !revoke_debt
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures erasure_late_issuance_owner_rule(accepted, owner, expected_owner, allowed),
))]
pub fn late_issuance_matches(accepted: bool, owner: &str, expected_owner: &str) -> bool {
    accepted && owner == expected_owner
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LateMaterial<'a> {
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub generation: Option<i64>,
    pub source: Option<Result<bool, ()>>,
    pub key: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(key =>
    ensures erasure_late_material_key_rule(material, sandbox, owner, generation, key),
))]
pub fn managed_material_key<'a>(
    material: LateMaterial<'a>,
    sandbox: &str,
    owner: &str,
    generation: i64,
) -> Option<&'a str> {
    if material.sandbox != Some(sandbox)
        || material.owner != Some(owner)
        || material.generation != Some(generation)
    {
        return None;
    }
    match material.source {
        None | Some(Ok(true)) => material.key,
        Some(Ok(false) | Err(())) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RevocationCustody<'a> {
    pub sandbox: Option<&'a str>,
    pub owner: Option<&'a str>,
    pub key: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures erasure_late_revocation_rule(candidate, row, sandbox, owner, key, allowed),
))]
pub fn cleared_late_key<T>(
    candidate: T,
    row: RevocationCustody<'_>,
    sandbox: &str,
    owner: &str,
    key: &str,
) -> Option<T> {
    if row.sandbox == Some(sandbox) && row.owner == Some(owner) && row.key == Some(key) {
        Some(candidate)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LateKeyConnection<'a> {
    Refuse,
    Use(Option<&'a str>),
}

/// Material without a route retains the existing pin.
#[cfg_attr(verus_keep_ghost, verus_spec(choice =>
    ensures erasure_late_key_connection_rule(pinned, route, choice),
))]
pub fn late_key_connection<'a>(
    pinned: Option<&'a str>,
    route: Option<Result<&'a str, ()>>,
) -> LateKeyConnection<'a> {
    match (pinned, route) {
        (_, None) => LateKeyConnection::Use(pinned),
        (Some(pin), Some(Ok(service))) if pin != service => LateKeyConnection::Refuse,
        (_, Some(Ok(service))) => LateKeyConnection::Use(Some(service)),
        (_, Some(Err(()))) => LateKeyConnection::Refuse,
    }
}
