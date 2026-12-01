//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::{Duration, SystemTime};

use cma_am_mongo_primitives::guarded::TransitionOutcome;
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{AgentProfileSnapshot, WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{
    Agent, RuntimeBinding, Sandbox, SandboxCredentialAuthority, WarmSandbox,
};
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimeResponse, PrepareAgentResourcesResponse, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, WorkspaceSource,
};

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::provision_timing::ProvisionTiming;
use super::support::{adapter_failure, credential_failure, funding_failure};
use super::SandboxWorker;
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(crate) struct ColdCreateReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) credential: SandboxCredentialAuthority,
    pub(crate) bootstrap: BootstrapRuntimeResponse,
    pub(in crate::sandbox) workspace: ColdWorkspaceSeed,
}

pub(crate) struct PreparedCreateReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) lineage: PreparedCreateLineage,
    pub(crate) credential: SandboxCredentialAuthority,
    pub(crate) resources: PrepareAgentResourcesResponse,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct PreparedCreateLineage {
    pub(crate) reserved: WarmSandbox,
    pub(crate) ownership_operation: String,
    pub(crate) workspace_profile: WorkspaceProfileSnapshot,
    pub(crate) agent_profile: AgentProfileSnapshot,
}

#[derive(serde::Serialize)]
pub(crate) struct CreateStartup {
    pub(crate) agent: Agent,
    pub(crate) lease: ActiveOpLease,
    pub(crate) receipt: Option<AdmissionReceipt>,
    pub(crate) hold: Option<String>,
}

pub(crate) struct CreateRollbackReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) startup: Option<CreateStartup>,
    pub(crate) observed_home: Option<layer3_adapter::HomeVolumeReceipt>,
}

/// The Workspace identity and configuration captured during Sandbox admission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sandbox) struct ColdWorkspaceSeed {
    pub(in crate::sandbox) id: WorkspaceId,
    pub(in crate::sandbox) profile: WorkspaceProfileSnapshot,
}

impl ColdWorkspaceSeed {
    pub(in crate::sandbox) fn plan(&self, clone_depth: u32) -> Result<WorkspacePlan, PhaseBError> {
        let profile = &self.profile.content;
        profile.validate().map_err(|_| PhaseBError::Fatal)?;
        let (source, connection) = match &profile.location {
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
            name: profile.workspace_name().map_err(|_| PhaseBError::Fatal)?,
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
        let mut timing = ProvisionTiming::new();
        let parent = store
            .read_executing_create(ctx)
            .await
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        let lineage = store
            .read_owned_prepared_create(&parent)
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
        timing.completed("prepared_runtime_ready");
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
        let held = store
            .read_owned_prepared_create(&current)
            .await
            .map_err(|_| retry(ctx))?;
        if held.as_ref() != Some(&lineage) {
            return Err(PhaseBError::CustodyLost);
        }
        let authority = material.authority.clone();
        let credential = super::initial_runtime::bootstrap_credential(&current, material)
            .map_err(|error| provider_failure(ctx, error))?;
        let request = crate::sandbox::native_prepared::prepared_create_request(
            &current,
            &lineage.reserved,
            ctx,
            credential,
        )
        .map_err(|error| provider_failure(ctx, error))?;
        let resources = adapter
            .prepare_agent_resources(&handle, &request)
            .await
            .map_err(|error| provider_failure(ctx, error))?;
        let branch = crate::sandbox::native_prepared::prepared_worktree_branch(current.id.as_str());
        crate::sandbox::native_prepared::verify_prepared_create_receipt(
            &request, &resources, &branch,
        )
        .map_err(|_| PhaseBError::Fatal)?;
        timing.completed("prepared_resources_confirmed");
        Ok(PreparedCreateReceipt {
            parent: current,
            lineage,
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
        let mut timing = ProvisionTiming::new();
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
        let allocate = crate::store::native_pool_admission::COLD_CREATE_LEASE.scope(
            ctx.clone(),
            self.bind_cold_runtime(store, ctx, parent.clone()),
        );
        let (bound, material) = tokio::join!(allocate, mint);
        bound?;
        let material = material?;
        timing.completed("cold_runtime_and_credential_ready");
        let (parent, credential, bootstrap) = self
            .execute_cold_bootstrap(store, ctx, plan, material)
            .await?;
        timing.completed("cold_bootstrap_confirmed");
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
            let key = ctx.keys().supervisor_operation_key("home-allocation");
            let home = layer2_core::sandbox::SandboxHome {
                request: layer3_adapter::HomeVolumeRequest {
                    volume_id: format!("home_{key}"),
                    sandbox_id: parent.id.to_string(),
                    policy,
                    scope: None,
                },
                receipt: None,
                released: false,
                native_pool: None,
            };
            home.validate(&parent.id).map_err(|_| PhaseBError::Fatal)?;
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
        loop {
            if let Some(home) = parent.lifecycle.home.as_deref().filter(|home| {
                home.native_pool.is_none() && home.receipt.is_none() && !home.released
            }) {
                // Rollback must be able to find the exact allocation even if prepare's
                // reply never reaches a worker. Recheck the persisted route on takeover.
                let scope = home.request.scope.as_ref().ok_or(PhaseBError::Fatal)?;
                if !adapter
                    .home_volumes()
                    .is_some_and(|storage| storage.accepts_scope(scope))
                {
                    return Err(PhaseBError::Fatal);
                }
                confirmed_dispatch(
                    ctx,
                    store.begin_cold_home_dispatch(ctx, &home.request).await,
                )?;
            }
            let Some(next) = crate::sandbox::home::next_home(
                adapter,
                &parent.id,
                parent.lifecycle.home.as_deref(),
                None,
            )
            .await
            .map_err(|error| provider_failure(ctx, error))?
            else {
                break;
            };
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

    pub(in crate::sandbox) async fn cold_provision_request(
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
    confirmed_dispatch(ctx, store.begin_cold_create_allocation(ctx).await)
}

fn confirmed_dispatch(
    ctx: &OperationContext,
    outcome: Result<TransitionOutcome, layer2_core::sandbox::SandboxStoreError>,
) -> Result<(), PhaseBError> {
    match outcome.map_err(|_| retry(ctx))? {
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

pub(super) fn retry(ctx: &OperationContext) -> PhaseBError {
    PhaseBError::RetryAfter(create_retry_delay(ctx.attempt))
}

fn create_retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(250 << attempt.min(3))
}

pub(in crate::sandbox) fn provider_failure(
    ctx: &OperationContext,
    error: AdapterError,
) -> PhaseBError {
    if matches!(error, AdapterError::StaleFence { .. }) {
        PhaseBError::CustodyLost
    } else if matches!(&error, AdapterError::RuntimeStartupHold(failure) if failure.consecutive >= 3)
    {
        PhaseBError::Fatal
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
    fn create_retry_delay_caps_at_two_seconds_across_takeover() {
        for (attempt, millis) in [(0, 250), (1, 500), (2, 1_000), (3, 2_000), (4, 2_000)] {
            assert_eq!(create_retry_delay(attempt), Duration::from_millis(millis));
        }
    }
}
