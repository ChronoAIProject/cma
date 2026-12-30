//! Decide ownership acknowledgement refusal from the actual protocol and token.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_ownership_acknowledgement_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct OwnerEvidence<'a> {
    pub protocol: u32,
    pub agent: &'a str,
    pub instance: &'a str,
    pub epoch: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum AcknowledgementRefusal {
    ProtocolMismatch,
    AuthorityLost,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_acknowledgement_rule(protocol, expected_protocol, echoed, retained, result)))]
pub fn acknowledgement_refusal(
    protocol: u32,
    expected_protocol: u32,
    echoed: OwnerEvidence<'_>,
    retained: OwnerEvidence<'_>,
) -> Option<AcknowledgementRefusal> {
    if protocol != expected_protocol {
        return Some(AcknowledgementRefusal::ProtocolMismatch);
    }
    if !owners_match(echoed, retained) {
        return Some(AcknowledgementRefusal::AuthorityLost);
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_token_rule(observed, expected, result)))]
pub fn owners_match(observed: OwnerEvidence<'_>, expected: OwnerEvidence<'_>) -> bool {
    observed.protocol == expected.protocol
        && observed.agent == expected.agent
        && observed.instance == expected.instance
        && observed.epoch == expected.epoch
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_agent_rule(observed, retained, agent, result)))]
pub fn lease_owner_matches(
    observed: OwnerEvidence<'_>,
    retained: OwnerEvidence<'_>,
    agent: &str,
) -> bool {
    owners_match(observed, retained) && retained.agent == agent
}
