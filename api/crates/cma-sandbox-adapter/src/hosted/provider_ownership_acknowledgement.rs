//! Decide ownership acknowledgement, lease matching and native receiver identity.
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

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_receiver_identity_rule(sandbox_id, generation, result)))]
pub fn native_receiver_identity(
    sandbox_id: Option<&str>,
    generation: Option<u64>,
) -> Option<(&str, u64)> {
    match (sandbox_id, generation) {
        (Some(id), Some(generation)) if !id.is_empty() && generation > 0 => Some((id, generation)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ChallengeRefusal {
    ProtocolMismatch,
    LeaseMismatch,
    MalformedNonce,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_challenge_rule(protocol, expected_protocol, lifetime, expected_lifetime, nonce_parsed, result)))]
pub fn challenge_refusal(
    protocol: u32,
    expected_protocol: u32,
    lifetime: u64,
    expected_lifetime: u64,
    nonce_parsed: bool,
) -> Option<ChallengeRefusal> {
    if protocol != expected_protocol {
        Some(ChallengeRefusal::ProtocolMismatch)
    } else if lifetime != expected_lifetime {
        Some(ChallengeRefusal::LeaseMismatch)
    } else if !nonce_parsed {
        Some(ChallengeRefusal::MalformedNonce)
    } else {
        None
    }
}
