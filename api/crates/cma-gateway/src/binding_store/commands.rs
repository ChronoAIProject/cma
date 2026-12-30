//! Retained binding and conversation fences inside the caller's command transaction.
use super::{binding_reset_input, require_single_binding_match, require_unique_index};
use crate::binding_documents::{integer, parent_fence_documents};
use crate::rules::binding_fence_rules::binding_authority_start;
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
    fn from(error: SandboxStoreError) -> Self {
        Self::Domain(error)
    }
}
impl From<mongodb::error::Error> for FenceError {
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
    // formal: blocked — Read the current binding and conversation through the caller's MongoDB session. | mongodb::Collection, ClientSession and Layer 2's BindingConversationAuthority | rules::binding_fence_rules::binding_authority_start proves the exact authorization prefix. The wrapper forwards the suffix and reuses the retained command-authority validation. | binding_documents::binding_command_fences_use_exact_authority_and_fresh_input
    pub async fn continuation_retry_proof(
        &self,
        envelope: &AgentCommandEnvelope,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<Option<BindingConversationAuthority>, FenceError> {
        let Some(id) = binding_command_id(&envelope.authorization.authority_id) else {
            return Ok(None);
        };
        require_unique_index(self.associations_verified)?;
        let Some(binding) = self
            .records
            .find_one(doc! {"_id":id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()?
        else {
            return Ok(None);
        };
        let Some(conversation) = self.conversations.find_one(doc! {"binding_id":id,"generation":integer(binding.generation)?,"record.agent_id":envelope.agent_id.as_str()}).session(&mut *session).await?.map(read_conversation).transpose()? else { return Ok(None); };
        let proof = BindingConversationAuthority {
            binding,
            conversation,
        };
        if proof.require_command(envelope).is_err() {
            return Ok(None);
        }
        Ok(Some(proof))
    }

    // Proof open — Prove the fence filter, matched-count refusal and same-session parent and child observations.
    pub async fn conversation_authority(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<(), FenceError> {
        let Some(proof) = proof else { return Ok(()) };
        require_unique_index(self.associations_verified)?;
        // Conversation CAS, retirement and key replacement all write this
        // parent, making the observation serializable with the command effect.
        self.fence_parent(&proof.binding.binding_id, proof.binding.revision, session)
            .await?;
        let binding = self
            .records
            .find_one(doc! {"_id": &proof.binding.binding_id})
            .session(&mut *session)
            .await?
            .map(read_binding)
            .transpose()?
            .ok_or(SandboxStoreError::Conflict)?;
        let key =
            layer2_core::sandbox::binding::store::conversation_storage_key(&proof.conversation);
        let conversation = self
            .conversations
            .find_one(doc! {"_id": key})
            .session(&mut *session)
            .await?
            .map(read_conversation)
            .transpose()?
            .ok_or(SandboxStoreError::Conflict)?;
        proof.require_current(&binding, &conversation)?;
        Ok(())
    }
}
