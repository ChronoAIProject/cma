//! Binding admission and keep-alive checks share the caller's transaction.
use super::{
    binding_driver_error, binding_keep_alive, BindingFenceStore, BindingKeepAlive, FenceError,
};
use crate::rules::binding_admission_records::{
    binding_admission_action, binding_admission_child, binding_admission_read,
    binding_read_address, map_binding_abort, BindingAdmission, BindingReadError,
};
use layer2_core::{
    resource_access::ResourcePolicyRecord,
    sandbox::{
        binding::{
            store::conversation_storage_key_for, BindingAdmissionFence, BindingConversation,
            ProviderBinding,
        },
        store::{AgentAdmission, SandboxAdmission, SandboxStoreError, WorkspaceAdmission},
        Sandbox, SandboxCredentialSource,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

impl From<BindingReadError<SandboxStoreError>> for FenceError {
    // formal: core — Apply the read decision as conflict for absence or return the original decoder error. | Layer 2 store error | rules::binding_admission_records::binding_admission_read
    fn from(error: BindingReadError<SandboxStoreError>) -> Self {
        Self::Domain(match error {
            BindingReadError::Missing => SandboxStoreError::Conflict,
            BindingReadError::Decode(error) => error,
        })
    }
}

impl BindingFenceStore<'_> {
    // formal: core — Apply the abort conversion to the original error from the caller's session. | MongoDB and Layer 2 errors | rules::binding_admission_records::binding_abort_result
    async fn fence(
        &self,
        fence: &BindingAdmissionFence,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<ProviderBinding, SandboxStoreError> {
        self.fence_transaction(fence, session, read_binding)
            .await
            .map_err(|error| {
                let aborted = match error {
                    FenceError::Domain(error) => Ok(error),
                    FenceError::Driver(error) => Err(error),
                };
                map_binding_abort(aborted, binding_driver_error)
            })
    }

    // formal: core — Apply the existing parent fence before reading the same ID in the caller's session. | MongoDB session and BSON decoder | rules::binding_admission_records::binding_read_address
    async fn fence_transaction(
        &self,
        fence: &BindingAdmissionFence,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<ProviderBinding, FenceError> {
        // Every conversation mutation also writes this document, so this fence
        // serializes creation with both parent and conversation retirement.
        self.fence_parent(&fence.binding_id, fence.revision, session)
            .await?;
        let (field, id) = binding_read_address(&fence.binding_id);
        let row = self
            .records
            .find_one(doc! {(field): id})
            .session(&mut *session)
            .await
            .map_err(FenceError::Driver)?;
        Ok(binding_admission_read(row.map(read_binding))?)
    }

    // formal: core — Apply the optional fence to the Sandbox in the same session before using the validated binding policy. | MongoDB session and Layer 2 admission | rules::binding_admission_records::binding_admission_action
    pub async fn admit_sandbox(
        &self,
        admission: &SandboxAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<Option<ResourcePolicyRecord>, SandboxStoreError> {
        if let BindingAdmission::Fence(fence) = binding_admission_action(admission.binding.as_ref())
        {
            let binding = self.fence(fence, session, read_binding).await?;
            fence.require_sandbox(&binding, &admission.sandbox)?;
            return binding.sandbox_resource_policy(&admission.sandbox);
        }
        Ok(None)
    }

    // formal: core — Apply the optional fence and the existing Workspace validation in the same session. | MongoDB session and Layer 2 admission | rules::binding_admission_records::binding_admission_action
    pub async fn admit_workspace(
        &self,
        admission: &WorkspaceAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
    ) -> Result<(), SandboxStoreError> {
        if let BindingAdmission::Fence(fence) = binding_admission_action(admission.binding.as_ref())
        {
            let binding = self.fence(fence, session, read_binding).await?;
            fence.require_workspace(&binding, &admission.workspace)?;
        }
        Ok(())
    }

    // formal: core — Apply the optional fence, exact child lookup and existing Agent admission check in the same session. | MongoDB session, BSON decoder and Layer 2 admission | rules::binding_admission_records::binding_admission_action
    pub async fn admit_agent(
        &self,
        admission: &AgentAdmission,
        session: &mut ClientSession,
        read_binding: fn(Document) -> Result<ProviderBinding, SandboxStoreError>,
        read_conversation: fn(Document) -> Result<BindingConversation, SandboxStoreError>,
    ) -> Result<(), FenceError> {
        if let BindingAdmission::Fence(fence) = binding_admission_action(admission.binding.as_ref())
        {
            let binding = self.fence_transaction(fence, session, read_binding).await?;
            let (field, parent, generation, child) = binding_admission_child(
                &fence.binding_id,
                fence.generation,
                fence
                    .conversation
                    .as_ref()
                    .map(|proof| proof.conversation_id.as_str()),
            )
            .ok_or(SandboxStoreError::Conflict)?;
            let key = conversation_storage_key_for(parent, generation, child);
            let row = self
                .conversations
                .find_one(doc! {(field): key})
                .session(&mut *session)
                .await
                .map_err(FenceError::Driver)?;
            let conversation = binding_admission_read(row.map(read_conversation))?;
            fence.require_agent(&binding, &conversation, admission)?;
        }
        Ok(())
    }
}

impl BindingFenceStore<'_> {
    // formal: blocked — Apply the keep-alive policy within the parent's MongoDB session. | mongodb::Collection and ClientSession | rules::binding_fence_rules::binding_keep_alive proves the exact owner and Sandbox match and the result for every retained setting. An absent MongoDB row maps to NotFound. | binding_documents::binding_keep_alive_requires_exact_parent_and_setting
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
        let setting = binding
            .profile
            .environment
            .as_ref()
            .map(|environment| environment.always_keep_alive);
        match binding_keep_alive(
            binding.sandbox_id.as_str(),
            sandbox.id.as_str(),
            binding.owner.as_str(),
            sandbox.owner.as_str(),
            setting,
        ) {
            BindingKeepAlive::Keep => Ok(Some(true)),
            BindingKeepAlive::Conflict => Err(SandboxStoreError::Conflict),
            BindingKeepAlive::Fence => {
                let fence = BindingAdmissionFence::environment(&binding);
                self.fence(&fence, session, read_binding).await?;
                Ok(Some(false))
            }
        }
    }
}
