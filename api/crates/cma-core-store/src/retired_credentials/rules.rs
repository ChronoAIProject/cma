//! Which stored credential rows belong to a retiring Sandbox and may be removed.

use crate::DOCUMENT_SCHEMA_VERSION;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Identity fields read from a stored credential or revocation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RetiredCredentialRow<'a> {
    pub schema: i64,
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub id: &'a str,
    pub key_valid: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid =>
    ensures credential_issuance_mint_rule(prefixed_uuid, digest, valid)
))]
pub fn credential_issuance_mint_matches(prefixed_uuid: Option<bool>, digest: bool) -> bool {
    match prefixed_uuid {
        Some(true) => true,
        _ => digest,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(id =>
    ensures retired_credential_id_rule(sandbox, suffix, id@)
))]
pub fn retired_credential_id(sandbox: &str, suffix: &str) -> String {
    let mut id = sandbox.to_owned();
    id.push_str(":");
    id.push_str(suffix);
    id
}

/// The stored credentials that can belong to one retired key.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetiredCredentialLookup<'a> {
    Key {
        sandbox: &'a str,
        key: &'a str,
    },
    /// Also find the sealed generation when another key occupies it.
    KeyOrGeneration {
        sandbox: &'a str,
        key: &'a str,
        generation: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(lookup =>
    ensures retired_credential_lookup_rule(sandbox, key, sealed_generation, lookup)
))]
pub fn retired_credential_lookup<'a>(
    sandbox: &'a str,
    key: &'a str,
    sealed_generation: Option<u64>,
) -> RetiredCredentialLookup<'a> {
    match sealed_generation {
        Some(generation) => RetiredCredentialLookup::KeyOrGeneration {
            sandbox,
            key,
            generation,
        },
        None => RetiredCredentialLookup::Key { sandbox, key },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retired_credential_row_rule(row, sandbox, owner, id, matches)
))]
pub fn retired_credential_row_matches(
    row: &RetiredCredentialRow<'_>,
    sandbox: &str,
    owner: &str,
    id: &str,
) -> bool {
    row.schema == DOCUMENT_SCHEMA_VERSION
        && row.sandbox == sandbox
        && row.owner == owner
        && row.id == id
        && row.key_valid
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation =>
    ensures retired_credential_generation_rule(stored, generation)
))]
pub fn retired_credential_generation(stored: i64) -> Option<u64> {
    if stored > 0 {
        Some(stored as u64)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures retired_credential_source_rule(managed, route_valid, allowed)
))]
pub fn retired_credential_source_allowed(managed: bool, route_valid: Option<bool>) -> bool {
    managed
        && match route_valid {
            Some(valid) => valid,
            None => true,
        }
}

// Rule — Only a matching row with managed source and a valid or absent route may be retired.
#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retired_credential_row_allowed_rule(row, sandbox, owner, id, managed, route_valid, matches)
))]
pub fn retired_credential_row_allowed(
    row: &RetiredCredentialRow<'_>,
    sandbox: &str,
    owner: &str,
    id: &str,
    managed: bool,
    route_valid: Option<bool>,
) -> bool {
    retired_credential_row_matches(row, sandbox, owner, id)
        && retired_credential_source_allowed(managed, route_valid)
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retired_credential_connection_rule(expected, stored, matches)
))]
pub fn retired_credential_connection_matches(expected: Option<&str>, stored: Option<&str>) -> bool {
    match (expected, stored) {
        (None, _) => true,
        (Some(expected), Some(stored)) => expected == stored,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retired_credential_material_rule(another, stored_key, key, stored_generation, generation, connection, matches)
))]
pub fn retired_credential_material_matches(
    another: bool,
    stored_key: &str,
    key: &str,
    stored_generation: u64,
    generation: Option<u64>,
    connection: bool,
) -> bool {
    !another && stored_key == key && generation == Some(stored_generation) && connection
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches =>
    ensures retired_credential_revocation_rule(another, qualified, stored_key, key, generation, matches)
))]
pub fn retired_credential_revocation_matches(
    another: bool,
    qualified: bool,
    stored_key: &str,
    key: &str,
    generation: Option<u64>,
) -> bool {
    !another && qualified && stored_key == key && generation.is_some()
}

#[cfg_attr(verus_keep_ghost, verus_spec(applied =>
    ensures retired_credential_delete_rule(deleted_rows, applied)
))]
pub fn retired_credential_delete_applied(deleted_rows: u64) -> bool {
    deleted_rows == 1
}
