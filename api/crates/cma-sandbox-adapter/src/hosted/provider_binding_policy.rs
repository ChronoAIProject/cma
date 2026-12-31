use cma_runtime_wire::provider_finality::digest;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_binding_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_binding_authority_rule(provenance, fence, result)))]
pub fn provider_binding_authority(provenance: &str, fence: u64) -> bool {
    digest(provenance) && fence != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_binding_rejoin_rule(retained, observed_boot, conversation, result)))]
pub fn provider_binding_rejoin(
    retained: Option<(&str, &str)>,
    observed_boot: Option<&str>,
    conversation: &str,
) -> bool {
    match (retained, observed_boot) {
        (Some((held_conversation, held_boot)), Some(observed_boot)) => {
            held_conversation == conversation && held_boot == observed_boot
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_tool_descriptor_rule(relay, local, result)))]
pub fn provider_tool_descriptor<'a, Credential>(
    relay: Option<(&'a str, &'a Credential)>,
    local: &'a str,
) -> (&'a str, Option<&'a Credential>) {
    match relay {
        Some((endpoint, credential)) => (endpoint, Some(credential)),
        None => (local, None),
    }
}
