//! Apply binding conversation writes inside the caller's MongoDB transaction.
use super::{
    binding_driver_error, require_single_binding_match, require_unique_index, BindingFenceStore,
    FenceError,
};
use crate::binding_documents::{
    conversation_requires_fresh_admission, conversation_save_documents, ConversationSaveDocuments,
};
use layer2_core::sandbox::{
    binding::{
        store::{conversation_storage_key, validate_conversation_write},
        BindingConversation, ProviderBinding,
    },
    store::SandboxStoreError,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

/// The application's retained schema and in-snapshot admission policy.
#[async_trait::async_trait]
pub trait ConversationWriteContext: Sync {
    fn decode_binding(&self, row: Document) -> Result<ProviderBinding, SandboxStoreError>;
    fn decode_conversation(&self, row: Document) -> Result<BindingConversation, SandboxStoreError>;
    async fn require_fresh(&self, session: &mut ClientSession) -> Result<(), SandboxStoreError>;
}

impl BindingFenceStore<'_> {
    /// Fence the parent and apply the validated conversation in the same session.
    // formal: blocked — Apply the conversation write in the caller's transaction. | mongodb::Collection, ClientSession, BSON and the Layer 2 aggregate validator | rules::binding_key_rules::unique_index proves the index refusal. rules::binding_fence_rules::conversation_fresh_admission, conversation_write_revision and binding_fence_matched prove the admission gate, revision selection and exact matched-count refusal. | binding_documents::binding_conversation_write_pins_admission_and_revision_fence
    pub async fn write_conversation(
        &self,
        binding_revision: u64,
        expected: Option<u64>,
        next: &BindingConversation,
        session: &mut ClientSession,
        context: &impl ConversationWriteContext,
    ) -> Result<(), SandboxStoreError> {
        require_unique_index(self.associations_verified)?;
        self.fence_parent(&next.binding_id, binding_revision, session)
            .await
            .map_err(|error| match error {
                FenceError::Domain(error) => error,
                FenceError::Driver(error) => binding_driver_error(error),
            })?;
        let binding = self
            .records
            .find_one(doc! {"_id": &next.binding_id})
            .session(&mut *session)
            .await
            .map_err(binding_driver_error)?
            .map(|row| context.decode_binding(row))
            .transpose()?
            .ok_or(SandboxStoreError::NotFound)?;
        let key = conversation_storage_key(next);
        let current = self
            .conversations
            .find_one(doc! {"_id": &key})
            .session(&mut *session)
            .await
            .map_err(binding_driver_error)?
            .map(|row| context.decode_conversation(row))
            .transpose()?;
        validate_conversation_write(&binding, binding_revision, current.as_ref(), expected, next)?;
        if conversation_requires_fresh_admission(expected, current.is_some(), &next.state) {
            context.require_fresh(session).await?;
        }
        match conversation_save_documents(next, expected, self.schema_version)? {
            ConversationSaveDocuments::Replace { filter, document } => {
                let result = self
                    .conversations
                    .replace_one(filter, document)
                    .session(&mut *session)
                    .await
                    .map_err(binding_driver_error)?;
                require_single_binding_match(result.matched_count)?;
            }
            ConversationSaveDocuments::Insert(document) => {
                self.conversations
                    .insert_one(document)
                    .session(&mut *session)
                    .await
                    .map_err(binding_driver_error)?;
            }
        }
        Ok(())
    }
}
