//! Bind Gateway admission fences to the decoders supplied by the caller.
use super::{BindingFenceStore, FenceError};
use layer2_core::{
    resource_access::ResourcePolicyRecord,
    sandbox::{
        binding::{BindingConversation, ProviderBinding},
        store::{AgentAdmission, SandboxAdmission, SandboxStoreError, WorkspaceAdmission},
        Sandbox,
    },
};
use mongodb::{bson::Document, ClientSession};

type BindingReader = fn(Document) -> Result<ProviderBinding, SandboxStoreError>;
type ConversationReader = fn(Document) -> Result<BindingConversation, SandboxStoreError>;

pub struct BindingTransactionAdmission<'a> {
    fences: BindingFenceStore<'a>,
    read_binding: BindingReader,
    read_conversation: ConversationReader,
}

impl<'a> BindingTransactionAdmission<'a> {
    // formal: no decision — Retain the supplied fence and both document decoders.
    pub fn new(
        fences: BindingFenceStore<'a>,
        read_binding: BindingReader,
        read_conversation: ConversationReader,
    ) -> Self {
        Self {
            fences,
            read_binding,
            read_conversation,
        }
    }

    // formal: core — Forward the original admission, transaction and binding decoder to the checked fence. | rules::binding_admission_records::binding_admission_action
    pub async fn admit_sandbox(
        &self,
        admission: &SandboxAdmission,
        session: &mut ClientSession,
    ) -> Result<Option<ResourcePolicyRecord>, SandboxStoreError> {
        self.fences
            .admit_sandbox(admission, session, self.read_binding)
            .await
    }

    // formal: core — Forward the original Workspace admission, transaction and binding decoder. | rules::binding_admission_records::binding_admission_action
    pub async fn admit_workspace(
        &self,
        admission: &WorkspaceAdmission,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fences
            .admit_workspace(admission, session, self.read_binding)
            .await
    }

    // formal: core — Forward the original Agent admission, transaction and both record decoders. | rules::binding_admission_records::binding_admission_action
    pub async fn admit_agent(
        &self,
        admission: &AgentAdmission,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        self.fences
            .admit_agent(
                admission,
                session,
                self.read_binding,
                self.read_conversation,
            )
            .await
    }

    // formal: core — Forward the original Sandbox, transaction and binding decoder to the checked keep-alive policy. | rules::binding_fence_rules::binding_keep_alive
    pub async fn keep_alive(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Option<bool>, SandboxStoreError> {
        self.fences
            .keep_alive(sandbox, session, self.read_binding)
            .await
    }
}
