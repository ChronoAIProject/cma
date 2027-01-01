use super::conversation_identity::{BindingConversation, BindingConversationState};
use super::model_identity::ProviderBinding;
use super::validation::{valid_id, valid_sha256};

use cma_types::{resource_access::ResourceOwner, AgentId, SubjectId, WorktreeId};
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("transfer_identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ProfileTransferRequest {
    pub source_binding_id: String,
    pub destination_binding_id: String,
    pub conversation_id: String,
    pub expected_agent_id: AgentId,
    pub expected_generation: u64,
    pub expected_destination_generation: u64,
    pub expected_incarnation: u64,
    pub owner: ResourceOwner,
    pub manager: SubjectId,
    pub operation_id: String,
    pub request_digest: String,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ProfileTransferReceipt {
    pub request: ProfileTransferRequest,
    pub source_conversation_id: String,
    pub destination_generation: u64,
    pub destination_agent_id: AgentId,
    pub destination_worktree_id: WorktreeId,
}

impl PartialEq for ProfileTransferRequest {
    // formal: core — Compare the exact retained values using same_transfer_request.
    fn eq(&self, other: &Self) -> bool {
        same_transfer_request(self, other)
    }
}

impl PartialEq for ProfileTransferReceipt {
    // formal: core — Compare the exact retained values using same_transfer_receipt.
    fn eq(&self, other: &Self) -> bool {
        same_transfer_receipt(self, other)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_request_equality_rule(left, right, result)))]
pub fn same_transfer_request(
    left: &ProfileTransferRequest,
    right: &ProfileTransferRequest,
) -> bool {
    left.source_binding_id.as_str() == right.source_binding_id.as_str()
        && left.destination_binding_id.as_str() == right.destination_binding_id.as_str()
        && left.conversation_id.as_str() == right.conversation_id.as_str()
        && left.expected_agent_id.as_str() == right.expected_agent_id.as_str()
        && left.expected_generation == right.expected_generation
        && left.expected_destination_generation == right.expected_destination_generation
        && left.expected_incarnation == right.expected_incarnation
        && match (&left.owner, &right.owner) {
            (ResourceOwner::Person { subject: a }, ResourceOwner::Person { subject: b })
            | (
                ResourceOwner::Organization { subject: a },
                ResourceOwner::Organization { subject: b },
            ) => a.as_str() == b.as_str(),
            _ => false,
        }
        && left.manager.as_str() == right.manager.as_str()
        && left.operation_id.as_str() == right.operation_id.as_str()
        && left.request_digest.as_str() == right.request_digest.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures transfer_receipt_equality_rule(left, right, result)))]
pub fn same_transfer_receipt(
    left: &ProfileTransferReceipt,
    right: &ProfileTransferReceipt,
) -> bool {
    same_transfer_request(&left.request, &right.request)
        && left.source_conversation_id.as_str() == right.source_conversation_id.as_str()
        && left.destination_generation == right.destination_generation
        && left.destination_agent_id.as_str() == right.destination_agent_id.as_str()
        && left.destination_worktree_id.as_str() == right.destination_worktree_id.as_str()
}

/// Check the retained transfer identifiers, generation bounds and digest spellings.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_transfer_request_rule(request, valid)))]
pub fn valid_transfer_request(request: &ProfileTransferRequest) -> bool {
    let agent = request.expected_agent_id.as_str();
    request.source_binding_id.as_str() != request.destination_binding_id.as_str()
        && valid_id(request.source_binding_id.as_str(), 1)
        && valid_id(request.destination_binding_id.as_str(), 1)
        && valid_id(request.conversation_id.as_str(), 8)
        && request.expected_generation > 0
        && request.expected_destination_generation > 0
        && !agent.is_empty()
        && agent.as_bytes().len() <= 128
        && !request.manager.as_str().is_empty()
        && valid_sha256(request.operation_id.as_str())
        && valid_sha256(request.request_digest.as_str())
}

/// Match the receipt to the original retired conversation and the new destination.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_transfer_source_rule(receipt, source, valid)))]
pub fn transfer_receipt_matches_source(
    receipt: &ProfileTransferReceipt,
    source: &BindingConversation,
) -> bool {
    let owner = match &receipt.request.owner {
        ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject,
    };
    owner.as_str() == source.owner.as_str()
        && receipt.request.source_binding_id.as_str() == source.binding_id.as_str()
        && receipt.request.expected_generation == source.generation
        && receipt.request.expected_agent_id.as_str() == source.agent_id.as_str()
        && receipt.source_conversation_id.as_str() == source.conversation_id.as_str()
        && matches!(source.state, BindingConversationState::Retired)
        && receipt.destination_generation == receipt.request.expected_destination_generation
        && receipt.destination_agent_id.as_str() != source.agent_id.as_str()
        && !receipt.destination_agent_id.as_str().is_empty()
        && !receipt.destination_worktree_id.as_str().is_empty()
}

/// Require the exact requested binding identities and authority on both records.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retained_transfer_authority_rule(request, source, destination, allowed)))]
pub fn profile_transfer_authorized(
    request: &ProfileTransferRequest,
    source: &ProviderBinding,
    destination: &ProviderBinding,
) -> bool {
    let (organization, subject) = match &request.owner {
        ResourceOwner::Person { subject } => (false, subject),
        ResourceOwner::Organization { subject } => (true, subject),
    };
    source.binding_id.as_str() == request.source_binding_id.as_str()
        && destination.binding_id.as_str() == request.destination_binding_id.as_str()
        && source.manager.as_str() == request.manager.as_str()
        && destination.manager.as_str() == request.manager.as_str()
        && source.profile.organization_owned == organization
        && destination.profile.organization_owned == organization
        && source.owner.as_str() == subject.as_str()
        && destination.owner.as_str() == subject.as_str()
}
