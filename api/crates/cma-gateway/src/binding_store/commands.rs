//! Retained binding and conversation fences inside the caller's command transaction.
use super::{binding_reset_input, require_single_binding_match, require_unique_index};
use crate::binding_documents::parent_fence_documents;
use crate::rules::binding_bson_rules::{
    command_association_lookup, command_binding_lookup, command_retry_authority,
};
use crate::rules::binding_fence_rules::{
    binding_authority_start, conversation_authority_read, conversation_authority_row,
    ConversationAuthorityInput,
};
use layer2_core::sandbox::{
    agent_io::{AgentCommandEnvelope, CommandReservation},
    binding::{
        BindingConversation, BindingConversationAuthority, ConversationResetState, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub enum FenceError {
    Domain(SandboxStoreError),
    Driver(mongodb::error::Error),
}
impl From<SandboxStoreError> for FenceError {
    // formal: no decision — Wrap the supplied domain error without changing it.
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for FenceError {
    // formal: no decision — Wrap the supplied driver error without changing it.
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}

/// Project the command authority to its binding identifier.
// formal: core — Slice the UTF-8 string after the verified ASCII prefix. | rules::binding_fence_rules::binding_authority_start
pub fn binding_command_id(authority: &str) -> Option<&str> {
    let start = binding_authority_start(authority.as_bytes())?;
    authority.get(start..)
}

/// Binding records and startup index evidence for a caller-owned transaction.
pub struct BindingFenceStore<'a> {
    pub(super) records: &'a Collection<Document>,
    pub(super) conversations: &'a Collection<Document>,
    pub(super) associations_verified: bool,
    pub(super) schema_version: i64,
}

impl<'a> BindingFenceStore<'a> {
    // formal: no decision — Keep the supplied collection, index evidence and schema version.
    pub fn new(
        records: &'a Collection<Document>,
        conversations: &'a Collection<Document>,
        associations_verified: bool,
        schema_version: i64,
    ) -> Self {
        Self {
            records,
            conversations,
            associations_verified,
            schema_version,
        }
    }

    /// Increment the retained parent fence under the submitted revision and caller's session.
    // formal: blocked — Increment the retained parent fence. | MongoDB Collection::update_one and ClientSession | rules::binding_fence_rules::{parent_fence, binding_fence_matched} prove the exact filter inputs, increment and single matched-row requirement. | binding_documents::binding_conversation_write_pins_admission_and_revision_fence
    pub async fn fence_parent(
        &self,
        id: &str,
        revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        let (filter, update) = parent_fence_documents(id, revision, self.schema_version)?;
        let result = self
            .records
            .update_one(filter, update)
            .session(&mut *session)
            .await?;
        require_single_binding_match(result.matched_count)?;
        Ok(())
    }

    // formal: blocked — Look up the retained reset state in the command transaction. | mongodb::Collection and ClientSession | rules::binding_fence_rules::binding_reset_input proves which submitted command needs the reset check and preserves both exact inputs. | binding_documents::binding_command_fences_use_exact_authority_and_fresh_input
    pub async fn current_input(
        &self,
        request: &CommandReservation,
        session: &mut ClientSession,
        read_reset: fn(&Document) -> Result<ConversationResetState, SandboxStoreError>,
    ) -> Result<(), FenceError> {
        if let Some((proof, event)) = binding_reset_input(
            request.envelope.continuation.is_some(),
            request.binding.as_ref(),
            request.envelope.command.external_event(),
        ) {
            // conversation_authority has already written this parent in this transaction.
            let row = self
                .records
                .find_one(doc! {"_id": &proof.binding.binding_id})
                .session(&mut *session)
                .await?
                .ok_or(SandboxStoreError::Conflict)?;
            read_reset(&row)?.require_input(proof, event)?;
        }
        Ok(())
    }

    /// Requeue bookkeeping only: current binding/conversation must still own this command.
    // formal: blocked — Read and decode the retained authority in the caller's session. | MongoDB Collection, ClientSession and the Layer 2 aggregate validator | command_binding_lookup, command_association_lookup and command_retry_authority select the complete lookups and retain only a validated proof. | binding_documents::continuation_retry_lookup_keeps_missing_and_corrupt_associations_distinct
    pub async fn continuation_retry_proof(
        &self,
        envelope: &AgentCommandEnvelope,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<Option<BindingConversationAuthority>, FenceError> {
        let authority = &envelope.authorization.authority_id;
        let Some(lookup) = command_binding_lookup(authority.as_bytes()) else {
            return Ok(None);
        };
        let Some(id) = authority.get(lookup.start..) else {
            return Ok(None);
        };
        require_unique_index(self.associations_verified)?;
        let Some(binding) = self
            .records
            .find_one(doc! {(lookup.key): id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()?
        else {
            return Ok(None);
        };
        let filter = command_association_lookup(id, binding.generation, envelope.agent_id.as_str())
            .ok_or_else(|| {
                SandboxStoreError::Corrupt("binding version exceeds the BSON integer range".into())
            })?;
        let Some(conversation) = self
            .conversations
            .find_one(doc! {
                (filter.binding.0): filter.binding.1,
                (filter.generation.0): filter.generation.1,
                (filter.agent.0): filter.agent.1,
            })
            .session(&mut *session)
            .await?
            .map(read_conversation)
            .transpose()?
        else {
            return Ok(None);
        };
        let proof = BindingConversationAuthority {
            binding,
            conversation,
        };
        let admitted = proof.require_command(envelope);
        Ok(command_retry_authority(proof, admitted.is_ok()))
    }

    // Proof open — The Gateway read plan and absent-row refusal are factored. The Layer 2 retained record comparison needs its exact lower rule.
    pub async fn conversation_authority(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<(), FenceError> {
        let input = proof.map(|proof| ConversationAuthorityInput {
            authority: proof,
            parent: (proof.binding.binding_id.as_str(), proof.binding.revision),
            child: (
                &proof.conversation.binding_id,
                proof.conversation.generation,
                &proof.conversation.conversation_id,
            ),
        });
        let Some(plan) = conversation_authority_read(input, self.associations_verified)
            .map_err(|reason| SandboxStoreError::Unavailable(reason.into()))?
        else {
            return Ok(());
        };
        // Conversation CAS, retirement and key replacement all write this
        // parent, making the observation serializable with the command effect.
        self.fence_parent(plan.parent.1, plan.parent.2, session)
            .await?;
        let binding = self
            .records
            .find_one(doc! {(plan.parent.0): plan.parent.1})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()?;
        let binding = conversation_authority_row(binding, SandboxStoreError::Conflict)?;
        let key = layer2_core::sandbox::binding::store::conversation_storage_key_for(
            plan.child.1, plan.child.2, plan.child.3,
        );
        let conversation = self
            .conversations
            .find_one(doc! {(plan.child.0): key})
            .session(&mut *session)
            .await?
            .map(read_conversation)
            .transpose()?;
        let conversation = conversation_authority_row(conversation, SandboxStoreError::Conflict)?;
        plan.authority.require_current(&binding, &conversation)?;
        Ok(())
    }
}
