//! Conversation-facing effects of the existing Agent file service.

use super::{
    AgentFileError, AgentFileService, AgentId, AuthorizedResource, CallerContext,
    ResourceAccessError, ResourceCapability, ResourceTarget, RuntimeHandle, Sandbox,
    SandboxAdapter, runtime,
};
use crate::resource_access::{AccessPurpose, ResourceAccessSnapshot};
use crate::sandbox::task_experience::TaskExperienceCapability;
use crate::{Caller, SubjectId};
use layer3_adapter::{
    AdapterError, BrowserAdapter, BrowserControlReceipt, BrowserControlRequest, BrowserReceipt,
    BrowserRequest,
};

pub struct BrowserFileEffects<'a> {
    service: &'a AgentFileService,
}

pub struct BrowserRuntime<'a> {
    service: &'a AgentFileService,
    adapter: &'a dyn BrowserAdapter,
}

pub enum BrowserCallError {
    File(AgentFileError),
    Unsupported,
    ContractMismatch,
    Rejected,
    IdentityConflict,
    Other,
}

impl AgentFileService {
    pub fn browser_effects(&self) -> BrowserFileEffects<'_> {
        BrowserFileEffects { service: self }
    }
}

impl<'a> BrowserFileEffects<'a> {
    pub async fn authorize(
        &self,
        caller: &Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> Result<AuthorizedResource, AgentFileError> {
        self.service
            .authorize(caller, context, credential, agent_id, capability, purpose)
            .await
    }

    pub async fn finish(
        &self,
        authorized: &AuthorizedResource,
        id: &AgentId,
        capability: ResourceCapability,
    ) -> Result<(), AgentFileError> {
        self.service.finish(authorized, id, capability).await
    }

    pub fn permits(&self, subject: &SubjectId, capability: TaskExperienceCapability) -> bool {
        self.service.task_experience.allows(subject, capability)
    }

    pub fn runtime(&self) -> Option<BrowserRuntime<'a>> {
        self.service
            .adapter
            .browser()
            .map(|adapter| BrowserRuntime {
                service: self.service,
                adapter,
            })
    }

    pub fn mounted_home(&self, sandbox: &Sandbox, id: &AgentId) -> Result<(), AgentFileError> {
        super::runtime_request(sandbox, id, "", false, |sandbox, _| {
            super::generation(sandbox).map(|_| ())
        })
    }

    pub fn can_modify_home(&self, authorized: &AuthorizedResource, subject: &SubjectId) -> bool {
        super::require_home_mutation(authorized, subject).is_ok()
    }

    pub async fn current_environment(
        &self,
        authorized: &AuthorizedResource,
        id: &AgentId,
    ) -> Result<ResourceAccessSnapshot, ResourceAccessError> {
        self.service
            .access
            .current_read_snapshot(
                authorized,
                &ResourceTarget::Agent {
                    agent_id: id.clone(),
                },
                ResourceCapability::ViewDetails,
            )
            .await
    }
}

impl BrowserRuntime<'_> {
    pub async fn control(
        &self,
        sandbox: &Sandbox,
        request: &BrowserControlRequest,
    ) -> Result<BrowserControlReceipt, BrowserCallError> {
        self.service
            .hydrate_runtime(sandbox)
            .await
            .map_err(BrowserCallError::File)?;
        let handle = RuntimeHandle(runtime(sandbox).map_err(BrowserCallError::File)?);
        self.adapter
            .browser_control(&handle, request)
            .await
            .map_err(browser_fault)
    }

    pub async fn observe(
        &self,
        sandbox: &Sandbox,
        request: &BrowserRequest,
    ) -> Result<BrowserReceipt, BrowserCallError> {
        self.service
            .hydrate_runtime(sandbox)
            .await
            .map_err(BrowserCallError::File)?;
        let handle = RuntimeHandle(runtime(sandbox).map_err(BrowserCallError::File)?);
        self.adapter
            .browser(&handle, request)
            .await
            .map_err(browser_fault)
    }
}

fn browser_fault(error: AdapterError) -> BrowserCallError {
    match error {
        AdapterError::Unsupported(_) => BrowserCallError::Unsupported,
        AdapterError::RuntimeContractMismatch(_) => BrowserCallError::ContractMismatch,
        AdapterError::Rejected(_) => BrowserCallError::Rejected,
        AdapterError::OperationIdentityConflict(_) => BrowserCallError::IdentityConflict,
        _ => BrowserCallError::Other,
    }
}
