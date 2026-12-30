//! Validate the requested revisions and identity of an immutable profile transfer.
use super::validation::{valid_id, valid_sha256};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_transfer_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransferRequestEvidence<'a> {
    pub source: &'a str,
    pub destination: &'a str,
    pub conversation: &'a str,
    pub source_generation: u64,
    pub destination_generation: u64,
    pub agent: &'a str,
    pub manager: &'a str,
    pub operation_id: &'a str,
    pub request_digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_request_rule(facts, result)))]
pub fn transfer_request_valid(facts: TransferRequestEvidence<'_>) -> bool {
    let agent = facts.agent.as_bytes();
    facts.source != facts.destination
        && valid_id(facts.source, 1)
        && valid_id(facts.destination, 1)
        && valid_id(facts.conversation, 8)
        && facts.source_generation != 0
        && facts.destination_generation != 0
        && !agent.is_empty()
        && agent.len() <= 128
        && !facts.manager.is_empty()
        && valid_sha256(facts.operation_id)
        && valid_sha256(facts.request_digest)
}
