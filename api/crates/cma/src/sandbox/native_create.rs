//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::{Duration, SystemTime};

use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{AgentProfileSnapshot, WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::sandbox::agent_io::AdmissionReceipt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Agent, Sandbox, SandboxCredentialAuthority, WarmSandbox};
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimeResponse, PrepareAgentResourcesResponse, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, WorkspaceSource,
};

use super::fenced_timeout::{OperationContext, PhaseBError};
use super::provision_timing::ProvisionTiming;
use super::support::{adapter_failure, credential_failure};
use super::{with_confirmed_sandbox_receiver, SandboxWorker};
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
        let identity = &request
            .provenance
            .as_ref()
            .ok_or(PhaseBError::Fatal)?
            .runtime;
        let resources = with_confirmed_sandbox_receiver(
            ctx,
            &handle,
            identity,
            adapter.prepare_agent_resources(&handle, &request),
        )
        .await
        .map_err(|_| retry(ctx))?
        .ok_or(PhaseBError::CustodyLost)?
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
struct FixtureColdCreateProgress<'a> {
    store: &'a layer2_core::sandbox::InMemorySandboxStore,
    now: SystemTime,
    started: tokio::time::Instant,
}

#[cfg(test)]
impl FixtureColdCreateProgress<'_> {
    fn now_ms(&self) -> i64 {
        let elapsed = super::home::ColdCreateProgress::now(self)
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("fixture clock is after Unix epoch");
        i64::try_from(elapsed.as_millis()).expect("fixture clock fits an operation timestamp")
    }

    fn read_executing(&self, ctx: &OperationContext) -> Result<Sandbox, PhaseBError> {
        self.store
            .read_numbered_sandbox_execution(&ctx.sandbox_id, &ctx.lease, self.now_ms())
            .ok_or(PhaseBError::CustodyLost)
    }
}

#[cfg(test)]
#[async_trait::async_trait]
impl super::home::ColdCreateProgress for FixtureColdCreateProgress<'_> {
    fn now(&self) -> SystemTime {
        self.now + self.started.elapsed()
    }

    fn require_placement(&self, ctx: &OperationContext) -> Result<(), PhaseBError> {
        self.read_executing(ctx).map(|_| ())
    }

    async fn record_dispatch(
        &self,
        ctx: &OperationContext,
        home: Option<&layer3_adapter::HomeVolumeRequest>,
    ) -> Result<
        cma_am_mongo_primitives::guarded::TransitionOutcome,
        layer2_core::sandbox::SandboxStoreError,
    > {
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        use layer2_core::sandbox::SandboxStoreError;
        match self.store.record_numbered_cold_dispatch(
            &ctx.sandbox_id,
            &ctx.lease,
            home,
            self.now_ms(),
        ) {
            Ok(()) => Ok(TransitionOutcome::Applied),
            Err(SandboxStoreError::Conflict) => Ok(TransitionOutcome::StaleFence),
            Err(error) => Err(error),
        }
    }

    async fn save_progress(
        &self,
        ctx: &OperationContext,
        revision: u64,
        parent: &Sandbox,
    ) -> Result<
        cma_am_mongo_primitives::guarded::TransitionOutcome,
        layer2_core::sandbox::SandboxStoreError,
    > {
        use cma_am_mongo_primitives::guarded::TransitionOutcome;
        use layer2_core::sandbox::SandboxStoreError;
        match self.store.save_numbered_sandbox_progress(
            &ctx.lease,
            revision,
            parent.clone(),
            self.now_ms(),
        ) {
            Ok(()) => Ok(TransitionOutcome::Applied),
            Err(SandboxStoreError::Conflict) => Ok(if self.read_executing(ctx).is_ok() {
                TransitionOutcome::Superseded
            } else {
                TransitionOutcome::StaleFence
            }),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
impl SandboxWorker {
    pub(in crate::sandbox) async fn execute_fixture_cold_create(
        &self,
        store: &layer2_core::sandbox::InMemorySandboxStore,
        ctx: &OperationContext,
        workspace: ColdWorkspaceSeed,
        now: SystemTime,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        if ctx.lease.op_kind != MajorOpKind::ProvisionSandbox
            || ctx.lease.phase != OpExecPhase::Executing
        {
            return Err(PhaseBError::CustodyLost);
        }
        let progress = FixtureColdCreateProgress {
            store,
            now,
            started: tokio::time::Instant::now(),
        };
        let parent = progress.read_executing(ctx)?;
        let execution = parent.work.execution.unwrap_or(self.config.execution);
        let plan = workspace.plan(execution.clone_depth)?;
        let credentials = self.dependencies.credentials.as_ref();
        let mint = async {
            let material = if parent.credential.source.is_managed() {
                credentials.issue(&parent, 1, now).await
            } else {
                credentials
                    .material(&parent.id, 1)
                    .await
                    .and_then(|material| {
                        material.ok_or_else(|| {
                            crate::sandbox::credential::CredentialError::Unavailable(
                                "provided fixture credential is absent".into(),
                            )
                        })
                    })
            };
            material.map_err(|error| {
                if credential_failure(error).is_retryable() {
                    retry(ctx)
                } else {
                    PhaseBError::Fatal
                }
            })
        };
        let allocate = crate::store::native_pool_admission::COLD_CREATE_LEASE.scope(
            ctx.clone(),
            self.bind_cold_runtime(&progress, ctx, parent.clone()),
        );
        let (bound, material) = tokio::join!(allocate, mint);
        bound?;
        let material = material?;
        let parent = progress.read_executing(ctx)?;
        let credential = material.authority.clone();
        let checked = super::initial_runtime::bootstrap_credential_at(
            &parent,
            material,
            super::home::ColdCreateProgress::now(&progress),
        )
        .map_err(|error| provider_failure(ctx, error))?;
        progress.read_executing(ctx)?;
        let bootstrap = self
            .dispatch_cold_bootstrap(&parent, ctx, plan, checked)
            .await
            .map_err(|error| provider_failure(ctx, error))?;
        Ok(ColdCreateReceipt {
            parent,
            credential,
            bootstrap,
            workspace,
        })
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
