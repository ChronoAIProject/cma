//! Presentation of an existing owner-link error. Never changes HTTP status.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("owner_refusal_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum OwnerRefusal {
    KeepJson,
    SignIn,
    Changed,
    Account,
    Incomplete,
    Retry,
    Disabled,
}

// Rule — Preserve explicit JSON. A hidden target and disabled authorization both use 404, with different guidance.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures owner_refusal_rule(status, enabled, json, result)
))]
pub fn owner_refusal(status: u16, enabled: bool, json: bool) -> OwnerRefusal {
    if json {
        return OwnerRefusal::KeepJson;
    }
    match status {
        401 => OwnerRefusal::SignIn,
        409 => OwnerRefusal::Changed,
        404 if !enabled => OwnerRefusal::Disabled,
        403 | 404 => OwnerRefusal::Account,
        400 | 415 | 422 => OwnerRefusal::Incomplete,
        _ => OwnerRefusal::Retry,
    }
}
