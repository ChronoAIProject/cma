//! Decisions over the binding parent and the Gateway attestation response.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("attestation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const ATTESTATION_LIMIT: usize = 16_384;

// Rule — Only a binding caller can look up one of the first 32 attachments.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_lookup_rule(binding_credential, index, result)))]
pub fn parent_lookup_allowed(binding_credential: bool, index: u8) -> bool {
    binding_credential && index < 32
}

// Rule — The observed binding proof is scoped to the exact requested binding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures parent_binding_rule(requested, granted, result)))]
pub fn parent_binding_matches(requested: &str, granted: &str) -> bool {
    requested == granted
}

// Rule — The requested binding must match the current grant before its original proof can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(proof => ensures exact_media_binding_grant_rule(requested, granted, proof)))]
pub fn exact_media_binding_grant<'a, Proof>(
    requested: &str,
    granted: Option<(&str, &'a Proof)>,
) -> Option<&'a Proof> {
    match granted {
        Some((granted_id, proof)) if parent_binding_matches(requested, granted_id) => Some(proof),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ExpectedActivity<'a> {
    pub event_id: &'a str,
    pub channel_id: &'a str,
    pub conversation_id: &'a str,
    pub reference: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct RetainedActivity<'a> {
    pub kind: Option<&'a str>,
    pub has_attachment_source: bool,
    pub event_id: Option<&'a str>,
    pub channel_id: Option<&'a str>,
    pub conversation_id: Option<&'a str>,
    pub reference: Option<&'a str>,
}

// Rule — Attestation must address the exact retained event and a present attachment source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activity_attestation_rule(&expected, &observed, result)))]
pub fn activity_attestation_matches(
    expected: ExpectedActivity<'_>,
    observed: RetainedActivity<'_>,
) -> bool {
    (observed.kind == Some("message") || observed.kind == Some("event"))
        && observed.has_attachment_source
        && observed.event_id == Some(expected.event_id)
        && observed.channel_id == Some(expected.channel_id)
        && observed.conversation_id == Some(expected.conversation_id)
        && observed.reference == Some(expected.reference)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AttestationObservation {
    RequestLength(usize),
    Headers {
        status: u16,
        content_length: Option<u64>,
    },
    Chunk {
        received: usize,
        added: usize,
    },
    CurrentFlag(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttestationAction {
    Continue,
    Invalid,
    Unavailable,
    Forbidden,
}

// Rule — Bound every Gateway message to 16,384 bytes and preserve the exact request, transport and source refusals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures attestation_action_rule(observed, result)))]
pub fn attestation_action(observed: AttestationObservation) -> AttestationAction {
    match observed {
        AttestationObservation::RequestLength(len) if len > ATTESTATION_LIMIT => {
            AttestationAction::Invalid
        }
        AttestationObservation::Headers {
            status,
            content_length,
        } if status != 200
            || matches!(content_length, Some(len) if len > ATTESTATION_LIMIT as u64) =>
        {
            AttestationAction::Unavailable
        }
        AttestationObservation::Chunk { received, added }
            if received > ATTESTATION_LIMIT || added > ATTESTATION_LIMIT - received =>
        {
            AttestationAction::Unavailable
        }
        AttestationObservation::CurrentFlag(false) => AttestationAction::Forbidden,
        _ => AttestationAction::Continue,
    }
}

// Rule — The attestation endpoint uses a web scheme with no credentials, query or fragment in its configured origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures gateway_origin_rule(scheme, username, has_password, has_query, has_fragment, result)))]
pub fn gateway_origin_is_allowed(
    scheme: &str,
    username: &str,
    has_password: bool,
    has_query: bool,
    has_fragment: bool,
) -> bool {
    (scheme == "http" || scheme == "https")
        && username.is_empty()
        && !has_password
        && !has_query
        && !has_fragment
}
