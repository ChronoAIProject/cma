#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct CredentialMarkers {
    pub renewal: bool,
    pub lifecycle: bool,
    pub mint: bool,
}

// Rule — Ordinary credentials require a matching Sandbox and no Channel credential keys.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_credential_rule(requested, stored, markers, result)))]
pub fn ordinary(requested: &str, stored: &str, markers: CredentialMarkers) -> bool {
    requested == stored && !(markers.renewal || markers.lifecycle || markers.mint)
}

// Rule — Credential provenance reads the original Sandbox primary key.
#[cfg_attr(verus_keep_ghost, verus_spec(query => ensures ordinary_sandbox_lookup_rule(sandbox, query)))]
pub fn ordinary_sandbox_lookup(sandbox: &str) -> (&'static str, &str) {
    ("_id", sandbox)
}

// Rule — A retained allocation or an unavailable lookup refuses ordinary credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures ordinary_retention_result_rule(result, allowed)))]
pub fn ordinary_retention_result<E>(result: &Result<bool, E>) -> bool {
    matches!(result, Ok(false))
}

// Rule — Permit credential effects only after ordinary provenance is confirmed, using the existing refusal message otherwise.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ordinary_credential_requirement_rule(ordinary, result)))]
pub fn require_ordinary_credentials(ordinary: bool) -> Result<(), &'static str> {
    if ordinary {
        Ok(())
    } else {
        Err("credential effects require the original Sandbox allocation and renewable human authority")
    }
}

// Rule — Only a successfully read present Sandbox row can reach the decoder.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures ordinary_observed_row_rule(observed, row)))]
pub fn ordinary_observed_row<T, E>(observed: Result<Option<T>, E>) -> Option<T> {
    match observed {
        Ok(document) => document,
        Err(_) => None,
    }
}

// Rule — Only the successfully decoded Sandbox can reach credential and retention checks.
#[cfg_attr(verus_keep_ghost, verus_spec(row => ensures ordinary_decoded_row_rule(decoded, row)))]
pub fn ordinary_decoded_row<T, E>(decoded: Result<T, E>) -> Option<T> {
    match decoded {
        Ok(sandbox) => Some(sandbox),
        Err(_) => None,
    }
}
