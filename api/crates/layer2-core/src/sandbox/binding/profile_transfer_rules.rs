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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransferBindingOwner<'a> {
    pub binding: &'a str,
    pub manager: &'a str,
    pub owner: &'a str,
    pub organization_owned: bool,
}

/// Authorize both requested bindings under the same owner kind and manager.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_authority_rule(source_id, destination_id, manager, owner, organization_owned, source, destination, result)))]
pub fn transfer_authority_allowed(
    source_id: &str,
    destination_id: &str,
    manager: &str,
    owner: &str,
    organization_owned: bool,
    source: TransferBindingOwner<'_>,
    destination: TransferBindingOwner<'_>,
) -> bool {
    source.binding == source_id
        && destination.binding == destination_id
        && source.manager == manager
        && destination.manager == manager
        && source.owner == owner
        && destination.owner == owner
        && source.organization_owned == organization_owned
        && destination.organization_owned == organization_owned
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransferSource<'a> {
    pub owner: &'a str,
    pub binding: &'a str,
    pub generation: u64,
    pub agent: &'a str,
    pub conversation: &'a str,
    pub retired: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct TransferReceiptEvidence<'a> {
    pub requested_owner: &'a str,
    pub requested_source: &'a str,
    pub requested_source_generation: u64,
    pub requested_source_agent: &'a str,
    pub recorded_source_conversation: &'a str,
    pub requested_destination_generation: u64,
    pub destination_generation: u64,
    pub destination_agent: &'a str,
    pub destination_worktree: &'a str,
}

/// The receipt must name the exact retired source and a distinct successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_receipt_rule(receipt, source, result)))]
pub fn transfer_receipt_matches(
    receipt: TransferReceiptEvidence<'_>,
    source: TransferSource<'_>,
) -> bool {
    receipt.requested_owner == source.owner
        && receipt.requested_source == source.binding
        && receipt.requested_source_generation == source.generation
        && receipt.requested_source_agent == source.agent
        && receipt.recorded_source_conversation == source.conversation
        && source.retired
        && receipt.requested_destination_generation == receipt.destination_generation
        && receipt.destination_agent != source.agent
        && !receipt.destination_agent.is_empty()
        && !receipt.destination_worktree.is_empty()
}
