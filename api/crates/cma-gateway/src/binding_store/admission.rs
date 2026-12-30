//! Binding admission and keep-alive checks share the caller's transaction.
use super::{binding_driver_error, BindingFenceStore, FenceError};
use crate::binding_documents::integer;
use layer2_core::{
    resource_access::ResourcePolicyRecord,
    sandbox::{
        binding::{BindingAdmissionFence, BindingConversation, ProviderBinding},
        store::{AgentAdmission, SandboxAdmission, SandboxStoreError, WorkspaceAdmission},
        Sandbox, SandboxCredentialSource,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

impl BindingFenceStore<'_> {
    // Proof open — Prove domain versus driver refusal through the caller's transaction.
    async fn fence(
        &self,
        fence: &BindingAdmissionFence,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<ProviderBinding, SandboxStoreError> {
        self.fence_transaction(fence, session, read_binding)
            .await
            .map_err(|error| match error {
                FenceError::Domain(error) => error,
                FenceError::Driver(error) => binding_driver_error(error),
            })
    }

    // Proof open — Prove the exact revision-filtered increment and same-session readback.
    async fn fence_transaction(
        &self,
        fence: &BindingAdmissionFence,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<ProviderBinding, FenceError> {
        // Every conversation mutation also writes this document, so this fence
        // serializes creation with both parent and conversation retirement.
        let result = self
            .records
            .update_one(
                doc! {
                    "_id": &fence.binding_id, "revision": integer(fence.revision)?,
                    "document_schema_version": self.schema_version,
                },
                doc! {"$inc": {"admission_fence": 1_i64}},
            )
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        if result.matched_count != 1 {
            return Err(SandboxStoreError::Conflict.into());
        }
        self.records
            .find_one(doc! {"_id": &fence.binding_id})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?
            .map(read_binding)
            .transpose()?
            .ok_or_else(|| SandboxStoreError::Conflict.into())
    }

    // Proof open — Prove the optional binding fence and retained parent checks across the MongoDB session.
    pub async fn admit_sandbox(
        &self,
        admission: &SandboxAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<Option<ResourcePolicyRecord>, SandboxStoreError> {
        if let Some(fence) = &admission.binding {
            let binding = self.fence(fence, session, read_binding).await?;
            fence.require_sandbox(&binding, &admission.sandbox)?;
            return binding.sandbox_resource_policy(&admission.sandbox);
        }
        Ok(None)
    }

    // Proof open — Prove the optional binding fence and retained parent checks across the MongoDB session.
    pub async fn admit_workspace(
        &self,
        admission: &WorkspaceAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<(), SandboxStoreError> {
        if let Some(fence) = &admission.binding {
            let binding = self.fence(fence, session, read_binding).await?;
            fence.require_workspace(&binding, &admission.workspace)?;
        }
        Ok(())
    }

    // Proof open — Prove the optional binding fence and retained parent checks across the MongoDB session.
    pub async fn admit_agent(
        &self,
        admission: &AgentAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<(), FenceError> {
        if let Some(fence) = &admission.binding {
            let binding = self.fence_transaction(fence, session, read_binding).await?;
            let proof = fence
                .conversation
                .as_ref()
                .ok_or(SandboxStoreError::Conflict)?;
            let key = format!(
                "{}:{:020}:{}",
                fence.binding_id, fence.generation, proof.conversation_id
            );
            let conversation = self
                .conversations
                .find_one(doc! {"_id": key})
                .session(&mut *session)
                .await
                .map_err(FenceError::Driver)?
                .map(read_conversation)
                .transpose()?
                .ok_or(SandboxStoreError::Conflict)?;
            fence.require_agent(&binding, &conversation, admission)?;
        }
        Ok(())
    }
}

impl BindingFenceStore<'_> {
    // Proof open — Prove the exact binding source, owner and Sandbox projection and when the fence is required.
    pub async fn keep_alive(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<Option<bool>, SandboxStoreError> {
        let SandboxCredentialSource::Binding { binding_id, .. } = &sandbox.credential.source else {
            return Ok(None);
        };
        let binding = self
            .records
            .find_one(doc! {"_id": binding_id})
            .session(&mut *session)
            .await
            .map_err(binding_driver_error)?
            .map(read_binding)
            .transpose()?
            .ok_or(SandboxStoreError::NotFound)?;
        if binding.sandbox_id != sandbox.id || binding.owner != sandbox.owner {
            return Err(SandboxStoreError::Conflict);
        }
        if binding
            .profile
            .environment
            .as_ref()
            .is_some_and(|environment| environment.always_keep_alive)
        {
            return Ok(Some(true));
        }
        let fence = BindingAdmissionFence::environment(&binding);
        self.fence(&fence, session, read_binding).await?;
        Ok(Some(false))
    }
}
