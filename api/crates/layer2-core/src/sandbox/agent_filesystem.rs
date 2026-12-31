//! Authorized access to the complete mounted Agent home.
//!
//! The control plane never opens a Sandbox home volume. This service authenticates a caller,
//! resolves the current Agent lineage, and asks the layer-3 runtime adapter to
//! perform a path-confined operation.
use super::{Sandbox, SandboxStatus};
use crate::resource_access::{
    AccessError, AccessPurpose, AuthorizedResource, CallerContext, ResourceAccessError,
    ResourceAccessService, ResourceCapability, ResourceTarget,
};
use crate::AgentId;
use futures_util::future::BoxFuture;
use layer3_adapter::{
    AdapterError, AgentFileDeleteReceipt, AgentFileDeleteRequest, AgentFileListReceipt,
    AgentFileListRequest, AgentFileReadReceipt, AgentFileReadRequest, AgentFileWriteReceipt,
    AgentFileWriteRequest, RuntimeHandle, SandboxAdapter,
};
use std::sync::Arc;
use std::time::SystemTime;
#[path = "agent_browser_service.rs"]
mod browser;
#[path = "agent_browser_control_service.rs"]
mod browser_control;
#[path = "computer_recovery/service.rs"]
mod computer_recovery;
#[path = "agent_environment_service.rs"]
mod environment;

mod read;
mod read_check;
mod rename;
mod scope;
use scope::{public_path, require_home_mutation};
mod write_target;
pub use write_target::FileWriteTarget;

#[derive(Debug, thiserror::Error)]
pub enum AgentFileError {
    #[error("the Sandbox owner's billing account has insufficient credits")]
    CreditRestricted,
    #[error(transparent)]
    RuntimeCapacity(super::RuntimeCapacityError),
    #[error(transparent)]
    Access(#[from] ResourceAccessError),
    #[error("invalid file path or request")]
    Invalid,
    #[error("file or directory name exceeds 255 UTF-8 bytes")]
    NameTooLong,
    #[error("file or directory does not exist")]
    NotFound,
    #[error("file exceeds the permitted size")]
    TooLarge,
    #[error("the Agent runtime is not available")]
    NotReady,
    #[error("the current file changed; refresh before saving")]
    Conflict,
    #[error("file rename is disabled")]
    RenameDisabled,
    #[error("a file or folder already has that name")]
    NameTaken,
    #[error("the folder does not permit this rename")]
    RenamePermission,
    #[error("filesystem access is unavailable on this runtime")]
    Unsupported,
    #[error("filesystem operation is temporarily unavailable")]
    Unavailable,
}
impl From<AdapterError> for AgentFileError {
    fn from(error: AdapterError) -> Self {
        if let Some(capacity) = super::RuntimeCapacityError::from_adapter(&error) {
            return Self::RuntimeCapacity(capacity);
        }
        match error {
            AdapterError::Unsupported(_) | AdapterError::RuntimeContractMismatch(_) => {
                Self::Unsupported
            }
            AdapterError::Rejected(detail) if detail.starts_with("file_not_found:") => {
                Self::NotFound
            }
            AdapterError::Rejected(detail) if detail.starts_with("file_name_taken:") => {
                Self::NameTaken
            }
            AdapterError::Rejected(detail) if detail.starts_with("file_too_large:") => {
                Self::TooLarge
            }
            AdapterError::Rejected(detail) if detail.contains("not ready") => Self::NotReady,
            AdapterError::Rejected(detail)
                if detail.contains("conflict") || detail.contains("changed") =>
            {
                Self::Conflict
            }
            AdapterError::Rejected(_) | AdapterError::OperationIdentityConflict(_) => Self::Invalid,
            error => {
                use crate::dependency_diagnostics::{Dependency, Failure, Reason};
                let reason = match error {
                    AdapterError::AtCapacity(_)
                    | AdapterError::TransactionCleanupCapacityExhausted => Reason::Capacity,
                    AdapterError::RuntimeLedgerHold(_) => Reason::RuntimeLedgerHold,
                    AdapterError::InputAuthorityUnavailable(_) => Reason::InputAuthority,
                    AdapterError::PromptNotWritten(_) => Reason::PromptNotWritten,
                    _ => Reason::Unavailable,
                };
                Failure::new(Dependency::Runtime, reason).record();
                Self::Unavailable
            }
        }
    }
}

pub struct AgentFileService {
    access: Arc<ResourceAccessService>,
    adapter: Arc<dyn SandboxAdapter>,
    runtime_hydrator: Option<Arc<dyn super::RetainedRuntimeHydrator>>,
    runtime_credit: Option<Arc<dyn super::runtime_credit::RuntimeCreditGate>>,
    task_experience: Arc<super::task_experience::TaskExperiencePolicy>,
    environment_cache: Option<Arc<environment::ObservationCache>>,
    read_timings: bool,
    runtime_policy: Option<Arc<cma_runtime_policy::SnapshotCell>>,
    rename_enabled: bool,
    computer_recovery: bool,
    recovery_desktop_admitted: bool,
}
impl AgentFileService {
    pub fn new(access: Arc<ResourceAccessService>, adapter: Arc<dyn SandboxAdapter>) -> Arc<Self> {
        Arc::new(Self {
            access,
            adapter,
            runtime_hydrator: None,
            runtime_credit: None,
            task_experience: Default::default(),
            environment_cache: None,
            read_timings: false,
            runtime_policy: None,
            rename_enabled: false,
            computer_recovery: false,
            recovery_desktop_admitted: false,
        })
    }

    pub fn with_runtime_credit(
        mut self: Arc<Self>,
        gate: Option<Arc<dyn super::runtime_credit::RuntimeCreditGate>>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure runtime credit before sharing file service")
            .runtime_credit = gate;
        self
    }

    pub fn with_runtime_hydrator(
        mut self: Arc<Self>,
        hydrator: Arc<dyn super::RetainedRuntimeHydrator>,
    ) -> Arc<Self> {
        Arc::get_mut(&mut self)
            .expect("configure runtime hydration before sharing file service")
            .runtime_hydrator = Some(hydrator);
        self
    }

    async fn hydrate_runtime(&self, sandbox: &Sandbox) -> Result<(), AgentFileError> {
        if let Some(hydrator) = &self.runtime_hydrator {
            let binding = sandbox.runtime.as_ref().ok_or(AgentFileError::NotReady)?;
            hydrator.hydrate(sandbox, binding).await?;
        }
        Ok(())
    }

    pub fn with_task_experience(
        self: Arc<Self>,
        policy: Arc<super::task_experience::TaskExperiencePolicy>,
    ) -> Arc<Self> {
        Arc::new(Self {
            access: self.access.clone(),
            adapter: self.adapter.clone(),
            runtime_hydrator: self.runtime_hydrator.clone(),
            runtime_credit: self.runtime_credit.clone(),
            task_experience: policy,
            environment_cache: self.environment_cache.clone(),
            read_timings: self.read_timings,
            runtime_policy: self.runtime_policy.clone(),
            rename_enabled: self.rename_enabled,
            computer_recovery: self.computer_recovery,
            recovery_desktop_admitted: self.recovery_desktop_admitted,
        })
    }

    pub fn with_background_environment(self: Arc<Self>, enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            access: self.access.clone(),
            adapter: self.adapter.clone(),
            runtime_hydrator: self.runtime_hydrator.clone(),
            runtime_credit: self.runtime_credit.clone(),
            task_experience: self.task_experience.clone(),
            environment_cache: enabled.then(|| Arc::new(environment::ObservationCache::new())),
            read_timings: self.read_timings,
            runtime_policy: self.runtime_policy.clone(),
            rename_enabled: self.rename_enabled,
            computer_recovery: self.computer_recovery,
            recovery_desktop_admitted: self.recovery_desktop_admitted,
        })
    }

    pub async fn list(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        path: &str,
    ) -> Result<AgentFileListReceipt, AgentFileError> {
        let authorized = self
            .authorize(
                caller,
                context,
                credential,
                agent_id,
                ResourceCapability::ViewFiles,
                AccessPurpose::Read,
            )
            .await?;
        let request = runtime_request(
            &authorized.snapshot.lineage.sandbox,
            agent_id,
            path,
            false,
            |sandbox, boot_id| {
                Ok(AgentFileListRequest {
                    owner_access: authorized
                        .decision
                        .allows(ResourceCapability::ManageSharing),
                    protected_paths: Vec::new(),
                    sandbox_id: sandbox.id.to_string(),
                    runtime_generation: generation(sandbox)?,
                    boot_id,
                    path: path.into(),
                })
            },
        )?;
        self.hydrate_runtime(&authorized.snapshot.lineage.sandbox)
            .await?;
        let mut response = self
            .adapter
            .list_agent_files(
                &RuntimeHandle(runtime(&authorized.snapshot.lineage.sandbox)?),
                &request,
            )
            .await?;
        self.finish(&authorized, agent_id, ResourceCapability::ViewFiles)
            .await?;
        response
            .entries
            .retain(|entry| public_path(agent_id, &entry.path, false).is_ok());
        Ok(response)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn write(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        path: &str,
        expected_sha256: Option<String>,
        content_base64: String,
        directory: bool,
        write_target: Option<&FileWriteTarget>,
    ) -> Result<AgentFileWriteReceipt, AgentFileError> {
        let authorized = self
            .authorize(
                caller,
                context,
                credential,
                agent_id,
                ResourceCapability::OperateAgent,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            )
            .await?;
        if let Some(target) = write_target {
            target.check(self, context, agent_id, &authorized).await?;
        }
        let request = runtime_request(
            &authorized.snapshot.lineage.sandbox,
            agent_id,
            path,
            false,
            |sandbox, boot_id| {
                Ok(AgentFileWriteRequest {
                    owner_access: authorized
                        .decision
                        .allows(ResourceCapability::ManageSharing),
                    protected_paths: Vec::new(),
                    sandbox_id: sandbox.id.to_string(),
                    runtime_generation: generation(sandbox)?,
                    boot_id,
                    path: path.into(),
                    expected_sha256,
                    content_base64,
                    directory,
                })
            },
        )?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        self.hydrate_runtime(&authorized.snapshot.lineage.sandbox)
            .await?;
        let response = self
            .adapter
            .write_agent_file(
                &RuntimeHandle(runtime(&authorized.snapshot.lineage.sandbox)?),
                &request,
            )
            .await?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        Ok(response)
    }

    pub async fn delete(
        &self,
        caller: &crate::Caller,
        context: Option<&CallerContext>,
        credential: Option<&str>,
        agent_id: &AgentId,
        path: &str,
        recursive: bool,
    ) -> Result<AgentFileDeleteReceipt, AgentFileError> {
        let authorized = self
            .authorize(
                caller,
                context,
                credential,
                agent_id,
                ResourceCapability::OperateAgent,
                AccessPurpose::Mutation {
                    started_at: SystemTime::now(),
                },
            )
            .await?;
        let request = runtime_request(
            &authorized.snapshot.lineage.sandbox,
            agent_id,
            path,
            true,
            |sandbox, boot_id| {
                Ok(AgentFileDeleteRequest {
                    owner_access: authorized
                        .decision
                        .allows(ResourceCapability::ManageSharing),
                    protected_paths: Vec::new(),
                    sandbox_id: sandbox.id.to_string(),
                    runtime_generation: generation(sandbox)?,
                    boot_id,
                    path: path.into(),
                    recursive,
                })
            },
        )?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        self.hydrate_runtime(&authorized.snapshot.lineage.sandbox)
            .await?;
        let response = self
            .adapter
            .delete_agent_file(
                &RuntimeHandle(runtime(&authorized.snapshot.lineage.sandbox)?),
                &request,
            )
            .await?;
        self.finish(&authorized, agent_id, ResourceCapability::OperateAgent)
            .await?;
        Ok(response)
    }

    /// Check the exact runtime operation before selecting an owning manager.
    /// This performs policy reads only; the serving handler still checks before IO.
    pub fn authorize_runtime_operation<'a>(
        &'a self,
        context: &'a CallerContext,
        credential: Option<&'a str>,
        id: &'a AgentId,
        capability: ResourceCapability,
        purpose: AccessPurpose,
        capture_write_target: bool,
    ) -> BoxFuture<'a, Result<Option<FileWriteTarget>, AgentFileError>> {
        // Keep the file authorization future out of the relay dispatch frame.
        Box::pin(async move {
            let authorized = self
                .authorize(
                    &context.caller,
                    Some(context),
                    credential,
                    id,
                    capability,
                    purpose,
                )
                .await?;
            let current = self
                .access
                .current_read_snapshot(
                    &authorized,
                    &ResourceTarget::Agent {
                        agent_id: id.clone(),
                    },
                    capability,
                )
                .await?;
            Ok(capture_write_target
                .then(|| FileWriteTarget::capture(context, authorized, &current.lineage.sandbox))
                .flatten())
        })
    }

    fn authorize<'a>(
        &'a self,
        caller: &'a crate::Caller,
        context: Option<&'a CallerContext>,
        credential: Option<&'a str>,
        id: &'a AgentId,
        capability: ResourceCapability,
        purpose: AccessPurpose,
    ) -> BoxFuture<'a, Result<AuthorizedResource, AgentFileError>> {
        // Keep the policy read out of the file operation poll frame.
        Box::pin(async move {
            let target = ResourceTarget::Agent {
                agent_id: id.clone(),
            };
            let authorized = if let Some(context) = context {
                if caller != &context.caller || !context.validate_principal() {
                    return Err(ResourceAccessError::Access(AccessError::NotFound).into());
                }
                self.access
                    .authorize(context, credential, &target, capability, purpose)
                    .await?
            } else {
                self.access
                    .authorize_personal(caller, &target, capability)
                    .await?
            };
            if matches!(purpose, AccessPurpose::Mutation { .. }) {
                // Legacy Agent operation rights never imply consent to modify the
                // complete mounted home. Only an owner or an explicitly accepted
                // view/write link grants that wider filesystem authority.
                require_home_mutation(&authorized, &caller.subject)?;
            }
            Ok(authorized)
        })
    }
    async fn finish(
        &self,
        authorized: &AuthorizedResource,
        id: &AgentId,
        capability: ResourceCapability,
    ) -> Result<(), AgentFileError> {
        let current = self
            .access
            .current_read_snapshot(
                authorized,
                &ResourceTarget::Agent {
                    agent_id: id.clone(),
                },
                capability,
            )
            .await?;
        // current_read_snapshot preserves the original policy fence, including
        // the exact typed link. A surviving legacy OperateAgent grant cannot
        // make an in-flight request adopt authority after that link is revoked.
        if current.lineage.sandbox.runtime != authorized.snapshot.lineage.sandbox.runtime
            || current.lineage.sandbox.lifecycle.home
                != authorized.snapshot.lineage.sandbox.lifecycle.home
            || current.lineage.sandbox.status != SandboxStatus::Active
        {
            return Err(AgentFileError::Conflict);
        }
        Ok(())
    }
}

fn runtime(sandbox: &Sandbox) -> Result<String, AgentFileError> {
    sandbox
        .runtime
        .as_ref()
        .map(|runtime| runtime.runtime_id.clone())
        .ok_or(AgentFileError::NotReady)
}
fn generation(sandbox: &Sandbox) -> Result<u64, AgentFileError> {
    sandbox
        .runtime
        .as_ref()
        .and_then(|r| r.provision_generation)
        .ok_or(AgentFileError::NotReady)
}
fn runtime_request<T>(
    sandbox: &Sandbox,
    agent_id: &AgentId,
    path: &str,
    remove: bool,
    build: impl FnOnce(&Sandbox, String) -> Result<T, AgentFileError>,
) -> Result<T, AgentFileError> {
    public_path(agent_id, path, remove)?;
    if !sandbox.status.accepts_work() {
        return Err(AgentFileError::NotReady);
    }
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .ok_or(AgentFileError::Unsupported)?;
    if home.released || home.receipt.is_none() || !home.request.policy.mounts_full_home() {
        return Err(AgentFileError::Unsupported);
    }
    let boot_id = sandbox
        .runtime
        .as_ref()
        .and_then(|r| r.boot_id.clone())
        .ok_or(AgentFileError::NotReady)?;
    build(sandbox, boot_id)
}
