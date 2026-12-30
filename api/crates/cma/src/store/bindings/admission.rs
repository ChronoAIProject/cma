//! Bind Gateway admission fences to the existing MongoDB transaction and error types.
use super::*;
use crate::store::agent_admission::helper_error::HelperError;
use cma_gateway::binding_store::FenceError;
use layer2_core::sandbox::{
    store::{AgentAdmission, SandboxAdmission, WorkspaceAdmission},
    Sandbox,
};
use mongodb::ClientSession;

impl BindingCollections {
    pub(in crate::store) async fn admit_sandbox(
        &self,
        admission: &SandboxAdmission,
        session: &mut ClientSession,
    ) -> Result<Option<layer2_core::resource_access::ResourcePolicyRecord>, SandboxStoreError> {
        self.fences()
            .admit_sandbox(admission, session, read_binding)
            .await
    }

    pub(in crate::store) async fn admit_workspace(
        &self,
        admission: &WorkspaceAdmission,
        session: &mut ClientSession,
    ) -> Result<(), SandboxStoreError> {
        self.fences()
            .admit_workspace(admission, session, read_binding)
            .await
    }

    pub(in crate::store) async fn admit_agent(
        &self,
        admission: &AgentAdmission,
        session: &mut ClientSession,
    ) -> Result<(), HelperError> {
        self.fences()
            .admit_agent(admission, session, read_binding, read_conversation)
            .await
            .map_err(|error| match error {
                FenceError::Domain(error) => HelperError::Domain(error),
                FenceError::Driver(error) => HelperError::Driver(error),
            })
    }

    pub(in crate::store) async fn keep_alive(
        &self,
        sandbox: &Sandbox,
        session: &mut ClientSession,
    ) -> Result<Option<bool>, SandboxStoreError> {
        self.fences()
            .keep_alive(sandbox, session, read_binding)
            .await
    }
}
