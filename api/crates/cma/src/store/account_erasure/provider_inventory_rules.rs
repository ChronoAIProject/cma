//! Select provider keys from a complete issued inventory for account erasure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_inventory_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProviderKeyMatch<'a> {
    pub key: &'a str,
    pub retained_operation: bool,
    pub retained_key: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures provider_read_allowed_rule(missing_proof, allowed)))]
pub fn provider_read_allowed(missing_proof: bool) -> bool {
    !missing_proof
}

#[cfg_attr(verus_keep_ghost, verus_spec(keys =>
    ensures provider_matching_keys_rule(observed@, keys@),
))]
pub fn matching_provider_keys<'a>(observed: &[ProviderKeyMatch<'a>]) -> Vec<&'a str> {
    let mut keys = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            keys@ == provider_key_prefix(observed@, index as nat),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let row = &observed[index];
        if row.retained_operation || row.retained_key {
            keys.push(row.key);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(provider_key_prefix, 2); }
        index += 1;
    }
    keys
}
