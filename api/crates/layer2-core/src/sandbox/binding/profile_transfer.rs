//! Exact transfer of a deleted partition between immutable profile bindings.
use super::profile_transfer_rules::{
    transfer_authority_allowed, transfer_receipt_matches, TransferBindingOwner,
    TransferReceiptEvidence, TransferSource,
};
use super::{BindingConversation, BindingConversationState, BindingError, ProviderBinding};
use crate::{resource_access::ResourceOwner, AgentId, SubjectId, WorktreeId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileTransferReceipt {
    pub request: ProfileTransferRequest,
    pub source_conversation_id: String,
    pub destination_generation: u64,
    pub destination_agent_id: AgentId,
    pub destination_worktree_id: WorktreeId,
}

impl ProfileTransferRequest {
    // formal: core — Check the immutable transfer request shape. | profile_transfer_rules::transfer_request_valid
    pub fn validate(&self) -> Result<(), BindingError> {
        if !super::profile_transfer_rules::transfer_request_valid(
            super::profile_transfer_rules::TransferRequestEvidence {
                source: &self.source_binding_id,
                destination: &self.destination_binding_id,
                conversation: &self.conversation_id,
                source_generation: self.expected_generation,
                destination_generation: self.expected_destination_generation,
                agent: self.expected_agent_id.as_str(),
                manager: self.manager.as_str(),
                operation_id: &self.operation_id,
                request_digest: &self.request_digest,
            },
        ) {
            return Err(BindingError::InvalidRequest(
                "invalid profile transfer".into(),
            ));
        }
        Ok(())
    }
    // formal: core — Require both exact owner kinds, bindings and managers. | profile_transfer_rules::transfer_authority_allowed
    pub fn authorize(
        &self,
        source: &ProviderBinding,
        destination: &ProviderBinding,
    ) -> Result<(), BindingError> {
        let (owner, organization_owned) = match &self.owner {
            ResourceOwner::Person { subject } => (subject, false),
            ResourceOwner::Organization { subject } => (subject, true),
        };
        if !transfer_authority_allowed(
            &self.source_binding_id,
            &self.destination_binding_id,
            self.manager.as_str(),
            owner.as_str(),
            organization_owned,
            transfer_binding_owner(source),
            transfer_binding_owner(destination),
        ) {
            return Err(BindingError::NotFound);
        }
        Ok(())
    }
}

impl ProfileTransferReceipt {
    // formal: core — Validate the request before matching the retained source and successor. | profile_transfer_rules::{transfer_request_valid, transfer_receipt_matches}
    pub fn validate_source(&self, source: &BindingConversation) -> Result<(), String> {
        self.request.validate().map_err(|error| error.to_string())?;
        let owner = match &self.request.owner {
            ResourceOwner::Person { subject } | ResourceOwner::Organization { subject } => subject,
        };
        if !transfer_receipt_matches(
            TransferReceiptEvidence {
                requested_owner: owner.as_str(),
                requested_source: &self.request.source_binding_id,
                requested_source_generation: self.request.expected_generation,
                requested_source_agent: self.request.expected_agent_id.as_str(),
                recorded_source_conversation: &self.source_conversation_id,
                requested_destination_generation: self.request.expected_destination_generation,
                destination_generation: self.destination_generation,
                destination_agent: self.destination_agent_id.as_str(),
                destination_worktree: self.destination_worktree_id.as_str(),
            },
            TransferSource {
                owner: source.owner.as_str(),
                binding: &source.binding_id,
                generation: source.generation,
                agent: source.agent_id.as_str(),
                conversation: &source.conversation_id,
                retired: source.state == BindingConversationState::Retired,
            },
        ) {
            return Err("profile transfer receipt disagrees with retired source".into());
        }
        Ok(())
    }
}

fn transfer_binding_owner(binding: &ProviderBinding) -> TransferBindingOwner<'_> {
    TransferBindingOwner {
        binding: &binding.binding_id,
        manager: binding.manager.as_str(),
        owner: binding.owner.as_str(),
        organization_owned: binding.profile.organization_owned,
    }
}
