//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{WorkspaceLocation, WorkspaceProfileContent};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{RuntimeBinding, Sandbox, SandboxCredentialAuthority, WarmSandbox};
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimeResponse, PrepareAgentResourcesResponse, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, WorkspaceSource,
};

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::support::{adapter_failure, credential_failure, funding_failure};
use super::SandboxWorker;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(in crate::sandbox) struct ColdCreateReceipt {
    pub(in crate::sandbox) parent: Sandbox,
    pub(in crate::sandbox) credential: SandboxCredentialAuthority,
    pub(in crate::sandbox) bootstrap: BootstrapRuntimeResponse,
    pub(in crate::sandbox) workspace: ColdWorkspaceSeed,
}

pub(in crate::sandbox) struct PreparedCreateReceipt {
    pub(in crate::sandbox) parent: Sandbox,
    pub(in crate::sandbox) reserved: WarmSandbox,
    pub(in crate::sandbox) credential: SandboxCredentialAuthority,
    pub(in crate::sandbox) resources: PrepareAgentResourcesResponse,
}

/// The Workspace identity and configuration captured during Sandbox admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sandbox) struct ColdWorkspaceSeed {
    pub(in crate::sandbox) id: WorkspaceId,
    pub(in crate::sandbox) profile: WorkspaceProfileContent,
}

impl ColdWorkspaceSeed {
    fn plan(&self, clone_depth: u32) -> Result<WorkspacePlan, PhaseBError> {
        self.profile.validate().map_err(|_| PhaseBError::Fatal)?;
        let (source, connection) = match &self.profile.location {
            WorkspaceLocation::Directory { .. } => (WorkspaceSource::Init, None),
            WorkspaceLocation::GitRepository { url, reference } => (
                WorkspaceSource::Clone {
                    url: url.clone(),
                    reference: reference.clone(),
                },
                None,
            ),
            WorkspaceLocation::RepositorySnapshot {
                url,
                reference,
                connection_id,
            } => (
                WorkspaceSource::RepositorySnapshot {
                    url: url.clone(),
                    reference: reference.clone(),
                },
                connection_id.clone(),
            ),
            WorkspaceLocation::PublicRepositorySnapshot { url, commit, .. } => (
                WorkspaceSource::PublicRepositorySnapshot {
                    url: url.clone(),
                    commit: commit.clone(),
                },
                None,
            ),
        };
        Ok(WorkspacePlan {
            workspace_id: self.id.to_string(),
            name: self
                .profile
                .workspace_name()
                .map_err(|_| PhaseBError::Fatal)?,
            source,
            clone_depth,
            repository_connection_id: connection,
        })
    }
}

impl SandboxWorker {
    pub(in crate::sandbox) async fn execute_prepared_create(
        &self,
        store: &MongoSandboxStore,
        credentials: &ManagedSandboxCredentials,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<PreparedCreateReceipt, PhaseBError> {
        if ctx.lease.op_kind != MajorOpKind::ClaimPreparedSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        let parent = store
            .read_executing_create(ctx)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let reserved = store
            .consumed_native_prepared_for_sandbox(&parent.id)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::Fatal)?;
        let binding = parent.runtime.as_ref().ok_or(PhaseBError::Fatal)?;
        let handle = RuntimeHandle::new(&binding.runtime_id);
        let spec = sandbox_spec(&parent, &self.config.deployment_id)
            .map_err(|error| provider_failure(ctx, error))?;
        let adoption = RuntimeAdoptionRequest::new(ctx.runtime_generation, handle.clone(), spec)
            .with_expected_image(&binding.runtime_version);
        let adapter = self.dependencies.adapter.as_ref();
        let observed = adapter
            .inspect_runtime(&adoption)
            .await
            .map_err(|error| provider_failure(ctx, error))?
            .ok_or_else(|| retry(ctx))?;
        crate::sandbox::runtime_attachment::validate_bound_inspection(
            &parent,
            ctx.runtime_generation,
            &observed,
        )
        .map_err(|error| provider_failure(ctx, error))?;
        if !observed
            .status
            .as_ref()
            .is_some_and(|status| status.installation_ready && !status.restore_pending)
        {
            return Err(PhaseBError::Fatal);
        }
        let material = credentials
            .issue_for_create(custody, &parent, ctx, SystemTime::now())
            .await
            .map_err(|error| {
                if credential_failure(error).is_retryable() {
                    retry(ctx)
                } else {
                    PhaseBError::Fatal
                }
            })?;
        let current = store
            .read_executing_create(ctx)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        if current.revision != parent.revision || current.runtime != parent.runtime {
            return Err(retry(ctx));
        }
        let authority = material.authority.clone();
        let credential = super::initial_runtime::bootstrap_credential(&current, material)
            .map_err(|error| provider_failure(ctx, error))?;
        let request = crate::sandbox::native_prepared::prepared_create_request(
            &current, &reserved, ctx, credential,
        )
        .map_err(|error| provider_failure(ctx, error))?;
        let resources = adapter
            .prepare_agent_resources(&handle, &request)
            .await
            .map_err(|error| provider_failure(ctx, error))?;
        if resources.authority_fence != request.authority_fence
            || resources.receipt.rt_op_id != request.request.rt_op_id
            || resources.receipt.resources.agent_id != request.request.resources.agent_id
            || resources.receipt.resources.base_commit != request.request.resources.base
            || resources.receipt.conversation_id != request.request.conversation_id
            || resources.receipt.output_stream_id.is_nil()
        {
            return Err(PhaseBError::Fatal);
        }
        Ok(PreparedCreateReceipt {
            parent: current,
            reserved,
            credential: authority,
            resources,
        })
    }

    pub(in crate::sandbox) async fn execute_cold_create(
        &self,
        store: &MongoSandboxStore,
        credentials: Option<&ManagedSandboxCredentials>,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        let (parent, id, profile) = store
            .read_cold_create_workspace(ctx)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let workspace = ColdWorkspaceSeed { id, profile };
        let execution = parent.work.execution.unwrap_or(self.config.execution);
        let plan = workspace.plan(execution.clone_depth)?;
        let mint = async {
            if parent.credential.source.is_managed() {
                let credentials = credentials.ok_or(PhaseBError::Fatal)?;
                credentials
                    .issue_for_create(custody, &parent, ctx, SystemTime::now())
                    .await
                    .map_err(|error| {
                        if credential_failure(error).is_retryable() {
                            retry(ctx)
                        } else {
                            PhaseBError::Fatal
                        }
                    })
            } else {
                // Provided keys are staged by admission and never cross the issuer boundary.
                custody
                    .get(&parent.id, 1)
                    .await
                    .map_err(|_| retry(ctx))?
                    .ok_or_else(|| retry(ctx))
            }
        };
        let (bound, material) =
            tokio::join!(self.bind_cold_runtime(store, ctx, parent.clone()), mint);
        bound?;
        let (parent, credential, bootstrap) = self
            .execute_cold_bootstrap(store, ctx, plan, material?)
            .await?;
        Ok(ColdCreateReceipt {
            parent,
            credential,
            bootstrap,
            workspace,
        })
    }

    async fn bind_cold_runtime(
        &self,
        store: &MongoSandboxStore,
        ctx: &OperationContext,
        mut parent: Sandbox,
    ) -> Result<(), PhaseBError> {
        if parent.runtime.is_some() {
            return Ok(());
        }
        confirm_allocation_dispatch(store, ctx).await?;
        if parent.work.execution.is_none() {
            parent.work.execution = Some(self.config.execution);
            save_progress(store, ctx, &mut parent).await?;
        }
        let adapter = self.dependencies.adapter.as_ref();
        if parent.lifecycle.home.is_none() {
            let policy = self.config.home_policy.clone().ok_or(PhaseBError::Fatal)?;
            let home = layer2_core::sandbox::SandboxHome::reserve(&parent.id, policy)
                .map_err(|_| PhaseBError::Fatal)?;
            let mut request = self.cold_provision_request(ctx, &parent).await?;
            request.native_canary_image = self
                .dependencies
                .store
                .canary_runtime_image(&parent)
                .await
                .map_err(|_| retry(ctx))?;
            let home = crate::sandbox::home_native::reserve(adapter, &request, home)
                .await
                .map_err(|error| provider_failure(ctx, error))?;
            parent.lifecycle.home = Some(Box::new(home));
            save_progress(store, ctx, &mut parent).await?;
        }
        while let Some(next) = crate::sandbox::home::next_home(
            adapter,
            &parent.id,
            parent.lifecycle.home.as_deref(),
            None,
        )
        .await
        .map_err(|error| provider_failure(ctx, error))?
        {
            parent.lifecycle.home = Some(Box::new(next));
            save_progress(store, ctx, &mut parent).await?;
        }
        let mut request = self.cold_provision_request(ctx, &parent).await?;
        let runtime_version = request
            .spec
            .runtime_image
            .clone()
            .ok_or(PhaseBError::Fatal)?;
        request.funded_until = self
            .funding
            .ensure_coverage(&parent, SystemTime::now())
            .await
            .map_err(|error| {
                if funding_failure(error).is_retryable() {
                    retry(ctx)
                } else {
                    PhaseBError::Fatal
                }
            })?;
        confirm_allocation_dispatch(store, ctx).await?;
        let handle = adapter
            .provision_runtime(&request)
            .await
            .map_err(|error| provider_failure(ctx, error))?;
        let status = crate::sandbox::runtime_attachment::provisioned_runtime_status(
            adapter,
            &request.spec,
            &handle,
            request.generation,
        )
        .await
        .map_err(|error| provider_failure(ctx, error))?
        .ok_or(PhaseBError::Fatal)?;
        parent.runtime = Some(RuntimeBinding {
            boot_id: Some(status.boot_id),
            runtime_id: handle.0,
            runtime_version,
            provision_generation: Some(ctx.runtime_generation),
            bound_at: layer2_core::now_rfc3339(),
        });
        parent.lifecycle.runtime_generation_high_water = ctx.runtime_generation;
        save_progress(store, ctx, &mut parent).await
    }

    async fn cold_provision_request(
        &self,
        ctx: &OperationContext,
        parent: &Sandbox,
    ) -> Result<RuntimeProvisionRequest, PhaseBError> {
        let mut spec = sandbox_spec(parent, &self.config.deployment_id)
            .map_err(|error| provider_failure(ctx, error))?;
        let (released, version) = self
            .initial_runtime_release(parent, &spec, ctx.runtime_generation)
            .await
            .map_err(|_| retry(ctx))?;
        if spec.runtime_image.is_none() {
            spec.runtime_image = Some(version);
        }
        let mut request = RuntimeProvisionRequest::new(ctx.runtime_generation, spec)
            .with_native_allocation_key(DeterministicKeyTree::runtime_allocation_name(
                parent.id.as_str(),
            ));
        request.released = released;
        Ok(request)
    }
}

async fn confirm_allocation_dispatch(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
) -> Result<(), PhaseBError> {
    match store
        .begin_cold_create_allocation(ctx)
        .await
        .map_err(|_| retry(ctx))?
    {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(PhaseBError::CustodyLost),
        TransitionOutcome::Superseded => Err(retry(ctx)),
    }
}

async fn save_progress(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    parent: &mut Sandbox,
) -> Result<(), PhaseBError> {
    let revision = parent.revision;
    parent.revision = revision.checked_add(1).ok_or(PhaseBError::Fatal)?;
    parent.updated_at = parent.updated_at.clone().max(layer2_core::now_rfc3339());
    match store
        .save_cold_create_progress(ctx, revision, parent)
        .await
        .map_err(|_| retry(ctx))?
    {
        TransitionOutcome::Applied => Ok(()),
        TransitionOutcome::StaleFence => Err(PhaseBError::CustodyLost),
        TransitionOutcome::Superseded => Err(retry(ctx)),
    }
}

fn retry(ctx: &OperationContext) -> PhaseBError {
    PhaseBError::RetryAfter(Duration::from_millis(250 << ctx.attempt.min(3)))
}

fn provider_failure(ctx: &OperationContext, error: AdapterError) -> PhaseBError {
    if matches!(error, AdapterError::StaleFence { .. }) {
        PhaseBError::CustodyLost
    } else if adapter_failure(error).is_retryable() {
        retry(ctx)
    } else {
        PhaseBError::Fatal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_workspace_seed_uses_the_reserved_binding_workspace() {
        let workspace_id = WorkspaceId("wks_binding_reserved".into());
        let repository = "https://github.com/fixture-owner/fixture-repository";
        let reference = "a".repeat(40);
        let seed = ColdWorkspaceSeed {
            id: workspace_id.clone(),
            profile: WorkspaceProfileContent {
                location: WorkspaceLocation::RepositorySnapshot {
                    url: repository.into(),
                    reference: Some(reference.clone()),
                    connection_id: Some("fixture-connection".into()),
                },
                name: "bound-workspace".into(),
                setup_commands: vec![],
                agent_profiles: vec![],
            },
        };
        let plan = seed.plan(12).unwrap();
        assert_eq!(plan.workspace_id, workspace_id.as_str());
        assert_eq!(plan.name, "bound-workspace");
        assert_eq!(plan.clone_depth, 12);
        assert_eq!(
            plan.repository_connection_id.as_deref(),
            Some("fixture-connection")
        );
        assert_eq!(
            plan.source,
            WorkspaceSource::RepositorySnapshot {
                url: repository.into(),
                reference: Some(reference),
            }
        );
        let mut invalid = seed;
        invalid.profile.name.clear();
        assert!(matches!(invalid.plan(12), Err(PhaseBError::Fatal)));
    }
}
