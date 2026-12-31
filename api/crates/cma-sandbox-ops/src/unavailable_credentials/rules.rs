#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

// Rule — Missing provider authority has the exact existing security refusal text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_authority_reason_rule(result)))]
pub fn provider_authority_reason() -> &'static str {
    "sandbox credentials require provider authentication authority"
}
