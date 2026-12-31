//! Select the prepaid funding credential source and check parsed billing destinations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("billing_config_decision_spec.rs");

// Rule — Only the exact true value of the Usage billing setting conflicts with NyxID funding.
#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures funding_emitter_rule(raw, conflict)))]
pub fn funding_emitter_conflicts(raw: Option<&str>) -> bool {
    crate::feature_validation::strict_switch(raw, false) == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum FundingCredentialPlan {
    Reference,
    ClientCredentials { id: String, secret: String },
    Incomplete,
}

// Rule — An empty reference is absent. Two supplied references select client credentials.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures funding_credentials_rule(id, secret, plan)))]
pub fn funding_credentials(id: Option<String>, secret: Option<String>) -> FundingCredentialPlan {
    let id = match id {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    let secret = match secret {
        Some(value) if !value.is_empty() => Some(value),
        _ => None,
    };
    match (id, secret) {
        (None, None) => FundingCredentialPlan::Reference,
        (Some(id), Some(secret)) => FundingCredentialPlan::ClientCredentials { id, secret },
        _ => FundingCredentialPlan::Incomplete,
    }
}

// RFC 9562 §5.4 assigns version 4 to UUIDv4: https://www.rfc-editor.org/rfc/rfc9562.html#section-5.4
// Rule — The supplied funding producer ID must match its canonical UUIDv4 serialization.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures funding_producer_id_rule(raw, canonical, version, valid)))]
pub fn funding_producer_id(raw: &str, canonical: &str, version: usize) -> bool {
    version == 4 && raw == canonical
}

// Rule — Keep the provider API version suffix exact, including the trailing slash.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures usage_api_path_rule(path@, valid)))]
pub fn usage_api_path_valid(path: &[u8]) -> bool {
    let n = path.len();
    n >= 8
        && path[n - 8] == b'/'
        && path[n - 7] == b'a'
        && path[n - 6] == b'p'
        && path[n - 5] == b'i'
        && path[n - 4] == b'/'
        && path[n - 3] == b'v'
        && path[n - 2] == b'1'
        && path[n - 1] == b'/'
}
