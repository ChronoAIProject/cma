//! Bind Gateway command fences to the store's existing handles and transaction errors.
use super::*;
use cma_gateway::binding_store::{BindingFenceStore, FenceError};
use layer2_core::sandbox::{
    agent_io::{AgentCommandEnvelope, CommandReservation},
    binding::BindingConversationAuthority,
};
use mongodb::ClientSession;

impl BindingCollections {
    pub(super) fn fences(&self) -> BindingFenceStore<'_> {
        BindingFenceStore::new(
            &self.records,
            &self.conversations,
            self.safety.associations_verified(),
            DOCUMENT_SCHEMA_VERSION,
        )
    }

    pub(super) async fn fence_parent(
        &self,
        id: &str,
        revision: u64,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fences()
            .fence_parent(id, revision, session)
            .await
            .map_err(|error| match error {
                FenceError::Domain(error) => error,
                FenceError::Driver(error) => driver(error),
            })
    }

    pub(in crate::store) async fn current_input(
        &self,
        request: &CommandReservation,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        self.fences()
            .current_input(request, session, reset::read_state)
            .await
    }

    pub(in crate::store) async fn continuation_retry_proof(
        &self,
        envelope: &AgentCommandEnvelope,
        session: &mut ClientSession,
    ) -> Result<Option<BindingConversationAuthority>, FenceError> {
        self.fences()
            .continuation_retry_proof(envelope, session, read_binding, read_conversation)
            .await
    }

    pub(in crate::store) async fn conversation_authority(
        &self,
        proof: Option<&BindingConversationAuthority>,
        session: &mut ClientSession,
    ) -> Result<(), FenceError> {
        self.fences()
            .conversation_authority(proof, session, read_binding, read_conversation)
            .await
    }
}

pub(in crate::store) fn command_fence_error(
    error: FenceError,
) -> crate::store::agent_commands::ApplyError {
    use crate::store::agent_commands::ApplyError;
    use layer2_core::sandbox::agent_io::CommandLedgerError;
    match error {
        FenceError::Driver(error) => ApplyError::Driver(error),
        FenceError::Domain(SandboxStoreError::Unavailable(_)) => {
            ApplyError::Domain(CommandLedgerError::Unavailable)
        }
        FenceError::Domain(SandboxStoreError::Corrupt(_)) => {
            ApplyError::Domain(CommandLedgerError::Corrupt)
        }
        FenceError::Domain(_) => ApplyError::Domain(CommandLedgerError::Conflict),
    }
}
impl From<FenceError> for crate::store::agent_conversation_store::ApplyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Driver(error) => Self::Driver(error),
            FenceError::Domain(error) => Self::Domain(error),
        }
    }
}
impl From<FenceError> for crate::store::sandbox_transactions::ApplyError {
    fn from(error: FenceError) -> Self {
        match error {
            FenceError::Driver(error) => Self::Driver(error),
            FenceError::Domain(error) => Self::Domain(error),
        }
    }
}
