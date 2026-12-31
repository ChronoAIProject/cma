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
