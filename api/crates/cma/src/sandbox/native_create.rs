//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::Duration;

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
use super::initial_runtime::InitialRuntimePurpose;
use super::provision_timing::ProvisionTiming;
use super::support::{adapter_failure, issue_create_credential};
pub(crate) use super::support::{create_issuance_refusal, settle_create_credential};
use super::{with_confirmed_sandbox_receiver, SandboxWorker};
use crate::sandbox::credential::{ManagedSandboxCredentials, SandboxCredentialCustody};
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};

pub(crate) struct ColdCreateReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) credential: SandboxCredentialAuthority,
    pub(crate) bootstrap: BootstrapRuntimeResponse,
    pub(in crate::sandbox) workspace: ColdWorkspaceSeed,
    pub(crate) pinned_agents: Option<PinnedAgents>,
}

/// The exact Agent Profile revisions the cold Workspace pins, resolved in
/// Phase B so Phase C admits its roster with the parent publication.
pub(crate) struct PinnedAgents {
    pub(crate) capabilities: layer2_core::RuntimeCapabilities,
    pub(crate) revisions: Vec<layer2_core::profiles::AgentProfileRevision>,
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

#[cfg_attr(test, derive(Clone))]
#[derive(serde::Serialize)]
pub(crate) struct CreateStartup {
    pub(crate) agent: Agent,
    pub(crate) lease: ActiveOpLease,
    pub(crate) receipt: Option<AdmissionReceipt>,
    pub(crate) hold: Option<String>,
}

#[cfg_attr(test, derive(Clone))]
pub(crate) enum RollbackHome {
    Observed(Box<layer3_adapter::HomeVolumeReceipt>),
    Outstanding,
}

#[cfg_attr(test, derive(Clone))]
pub(crate) struct CreateRollbackReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) startup: Option<CreateStartup>,
    pub(crate) observed_home: Option<RollbackHome>,
    pub(crate) detached_home:
        Option<crate::store::warm_pools_v2::adapter_contract::DetachedHomeAuthority>,
    pub(crate) claim_cleanup: Option<layer3_adapter::agent_sandbox::NativePoolCleanup>,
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
        let inspect = async {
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
            Ok(())
        };
        let mint = issue_create_credential(credentials, custody, &parent, ctx);
        let (inspected, material) = tokio::join!(inspect, mint);
        let ((), material) = settle_create_credential(store, ctx, inspected, Ok(material)).await?;
        timing.completed("prepared_runtime_ready");
        let (current, held) = tokio::join!(
            store.read_executing_create(ctx),
            store.read_owned_prepared_create(&parent),
        );
        let current = current
            .map_err(|_| retry(ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        if current.revision != parent.revision || current.runtime != parent.runtime {
            return Err(retry(ctx));
        }
        let held = held.map_err(|_| retry(ctx))?;
        if held.as_ref() != Some(&lineage)
            || current.owner != parent.owner
            || current.origin != parent.origin
            || current.profile != parent.profile
            || current.lifecycle.home != parent.lifecycle.home
        {
            return Err(PhaseBError::CustodyLost);
        }
        let authority = material.authority.clone();
        let credential = super::initial_runtime::bootstrap_credential(&current, material)?;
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
        let pinned_agents = self.pinned_agents(store, &profile, ctx).await?;
        let workspace = ColdWorkspaceSeed { id, profile };
        let execution = parent.work.execution.unwrap_or(self.config.execution);
        let plan = workspace.plan(execution.clone_depth)?;
        // Binding and mint custody both write the parent. A failed allocation
        // must leave the one credential dispatch available for recovery.
        let freshly_bound = crate::sandbox::home_native::COLD_CREATE_ALLOCATION
            .scope((), self.bind_cold_runtime(store, ctx, parent.clone()))
            .await?;
        let material = if parent.credential.source.is_managed() {
            let credentials = credentials.ok_or(PhaseBError::Fatal)?;
            match issue_create_credential(credentials, custody, &parent, ctx).await {
                Ok(material) => material,
                Err(error) => return Err(create_issuance_refusal(store, ctx, error).await),
            }
        } else {
            // Provided keys are staged by admission and never cross the issuer boundary.
            custody
                .get(&parent.id, 1)
                .await
                .map_err(|_| retry(ctx))?
                .ok_or_else(|| retry(ctx))?
        };
        timing.completed("cold_runtime_and_credential_ready");
        let (parent, credential, bootstrap) = self
            .execute_cold_bootstrap_with_bound(store, ctx, plan, material, freshly_bound)
            .await?;
        timing.completed("cold_bootstrap_confirmed");
        Ok(ColdCreateReceipt {
            parent,
            credential,
            bootstrap,
            workspace,
            pinned_agents,
        })
    }

    /// A Workspace that pins Agents publishes with every one of them or not
    /// at all. An unsupported runtime or an unresolvable pin fails the Create
    /// closed before allocation; only an unavailable read is retried.
    async fn pinned_agents(
        &self,
        store: &MongoSandboxStore,
        profile: &WorkspaceProfileSnapshot,
        ctx: &OperationContext,
    ) -> Result<Option<PinnedAgents>, PhaseBError> {
        if profile.content.agent_profiles.is_empty() {
            return Ok(None);
        }
        let capabilities = crate::sandbox::runtime_mapping::runtime_capabilities(
            self.dependencies.adapter.capabilities(),
        );
        if capabilities
            .require([layer2_core::RuntimeCapability::Conversation])
            .is_err()
        {
            return Err(PhaseBError::Fatal);
        }
        let revisions = store
            .read_pinned_agent_revisions(profile)
            .await
            .map_err(|error| match error {
                layer2_core::sandbox::store::SandboxStoreError::Unavailable(_) => retry(ctx),
                _ => PhaseBError::Fatal,
            })?;
        Ok(Some(PinnedAgents {
            capabilities,
            revisions,
        }))
    }

    pub(in crate::sandbox) async fn cold_provision_request(
        &self,
        ctx: &OperationContext,
        parent: &Sandbox,
    ) -> Result<RuntimeProvisionRequest, PhaseBError> {
        self.cold_runtime_request(ctx, parent, InitialRuntimePurpose::Provision)
            .await
            .map(|(request, _)| request)
    }

    pub(super) async fn cold_runtime_request(
        &self,
        ctx: &OperationContext,
        parent: &Sandbox,
        purpose: InitialRuntimePurpose,
    ) -> Result<(RuntimeProvisionRequest, bool), PhaseBError> {
        let mut spec = sandbox_spec(parent, &self.config.deployment_id)
            .map_err(|error| provider_failure(ctx, error))?;
        let selected = self
            .initial_runtime_release(parent, &spec, ctx.runtime_generation, purpose)
            .await
            .map_err(|_| retry(ctx))?;
        if spec.runtime_image.is_none() {
            spec.runtime_image = Some(selected.version);
        }
        let mut request = RuntimeProvisionRequest::new(ctx.runtime_generation, spec)
            .with_native_allocation_key(DeterministicKeyTree::runtime_allocation_name(
                parent.id.as_str(),
            ));
        request.released = selected.released;
        Ok((request, selected.requires_current_release))
    }
}

pub(super) fn retry(ctx: &OperationContext) -> PhaseBError {
    PhaseBError::RetryAfter(create_retry_delay(ctx.attempt))
}

// formal: core — Convert the ordinary Create retry plan into a Duration. | cma_sandbox_ops::create_retry::create_retry_delay_ms
fn create_retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(cma_sandbox_ops::create_retry::create_retry_delay_ms(
        attempt, false,
    ))
}

// formal: core — Pass the exact pre-bind observation and the durable attempt into the Create retry rule. | cma_sandbox_ops::create_retry::create_retry_delay_ms
pub(super) fn cold_provision_failure(ctx: &OperationContext, error: AdapterError) -> PhaseBError {
    let running_member_pending = error.is_native_create_running_member_pending();
    if !running_member_pending {
        return provider_failure(ctx, error);
    }
    let delay =
        cma_sandbox_ops::create_retry::create_retry_delay_ms(ctx.attempt, running_member_pending);
    tracing::debug!(
        sandbox_id = ctx.sandbox_id.as_str(),
        attempt = ctx.attempt,
        delay_ms = delay,
        "Create waiting for native member readiness after the runtime started"
    );
    PhaseBError::RetryAfter(Duration::from_millis(delay))
}

pub(in crate::sandbox) fn provider_failure(
    ctx: &OperationContext,
    error: AdapterError,
) -> PhaseBError {
    if matches!(error, AdapterError::StaleFence { .. }) {
        PhaseBError::CustodyLost
    } else if matches!(&error, AdapterError::RuntimeStartupHold(failure)
        if failure.consecutive >= layer3_adapter::RuntimeStartupFailure::START_LIMIT)
    {
        PhaseBError::Fatal
    } else if adapter_failure(error).is_retryable() {
        retry(ctx)
    } else {
        PhaseBError::Fatal
    }
}

/// The exact inputs of one applied Create rollback commit, kept so tests can
/// replay the identical publication.
#[cfg(test)]
pub(crate) struct CommittedCreateRollback {
    pub(crate) ctx: OperationContext,
    pub(crate) proof: super::fenced_timeout::QuiescenceProof,
    pub(crate) cause: super::fenced_timeout::RollbackCause,
    pub(crate) receipt: CreateRollbackReceipt,
    pub(crate) at: String,
}

#[cfg(test)]
static APPLIED_CREATE_ROLLBACKS: std::sync::Mutex<Vec<CommittedCreateRollback>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
impl CommittedCreateRollback {
    pub(crate) fn applied(self) {
        APPLIED_CREATE_ROLLBACKS.lock().unwrap().push(self);
    }

    /// Every applied Create rollback commit recorded for this Sandbox.
    pub(crate) fn take(sandbox: &layer2_core::SandboxId) -> Vec<Self> {
        let mut applied = APPLIED_CREATE_ROLLBACKS.lock().unwrap();
        let (taken, kept) = applied
            .drain(..)
            .partition(|commit| commit.ctx.sandbox_id == *sandbox);
        *applied = kept;
        taken
    }
}

/// What a settled Create rollback's receipt digest covered, with the retry
/// schedule its parent carried before that terminal, so tests can rebuild the
/// row an earlier set-only terminal left and replay against it.
#[cfg(test)]
pub(crate) struct SettledCreateRollbackDigest {
    pub(crate) sandbox_id: layer2_core::SandboxId,
    pub(crate) mutation: mongodb::bson::Document,
    pub(crate) companions: mongodb::bson::Document,
    pub(crate) retry_schedule: mongodb::bson::Document,
}

#[cfg(test)]
static SETTLED_CREATE_ROLLBACKS: std::sync::Mutex<Vec<SettledCreateRollbackDigest>> =
    std::sync::Mutex::new(Vec::new());

#[cfg(test)]
impl SettledCreateRollbackDigest {
    pub(crate) fn record(
        sandbox_id: &layer2_core::SandboxId,
        (mutation, companions): &(mongodb::bson::Document, mongodb::bson::Document),
        persisted: &mongodb::bson::Document,
    ) {
        let retry_schedule = ["op_retry_at_ms", "op_attempt"]
            .into_iter()
            .filter_map(|field| Some((field.to_owned(), persisted.get(field)?.clone())))
            .collect();
        SETTLED_CREATE_ROLLBACKS.lock().unwrap().push(Self {
            sandbox_id: sandbox_id.clone(),
            mutation: mutation.clone(),
            companions: companions.clone(),
            retry_schedule,
        });
    }

    /// Every staged Create rollback terminal recorded for this Sandbox.
    pub(crate) fn take(sandbox: &layer2_core::SandboxId) -> Vec<Self> {
        let mut settled = SETTLED_CREATE_ROLLBACKS.lock().unwrap();
        let (taken, kept) = settled
            .drain(..)
            .partition(|digest| digest.sandbox_id == *sandbox);
        *settled = kept;
        taken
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

    #[test]
    fn cold_create_provider_failure_paces_only_the_running_pending_member() {
        use super::super::fenced_timeout::{OperationResource, QuiescenceTarget};
        use layer3_adapter::agent_sandbox::NativeClaimGuardReason as Guard;
        use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass};

        let mut ctx = OperationContext {
            sandbox_id: layer2_core::SandboxId("sbx-create-retry-fixture".into()),
            resource: OperationResource::Sandbox,
            lease: ActiveOpLease::successor(
                None,
                "create-retry-fixture".into(),
                MajorOpKind::ProvisionSandbox,
                "member-fixture".into(),
                0,
            )
            .unwrap(),
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 2,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "allocation-fixture".into(),
                claim: None,
                controller: None,
            },
        };
        let retryable = [
            (
                AdapterError::NativeClaimNotReady(Guard::RunningMemberPending),
                250,
            ),
            (AdapterError::NativeClaimNotReady(Guard::Pending), 1_000),
            (AdapterError::NativeClaimNotReady(Guard::TimedOut), 1_000),
            (
                AdapterError::NativeClaimNotReady(Guard::Unschedulable),
                1_000,
            ),
            (AdapterError::NativeClaimNotReady(Guard::CrashLoop), 1_000),
            (
                AdapterError::NativeClaimNotReady(Guard::ContainerBlocked),
                1_000,
            ),
            (AdapterError::NativeClaimNotReady(Guard::Restarting), 1_000),
            (AdapterError::NativeClaimNotReady(Guard::Inactive), 1_000),
            (AdapterError::Unavailable("fixture".into()), 1_000),
        ];
        for attempt in [2, 12] {
            ctx.attempt = attempt;
            for (error, delay_at_two) in &retryable {
                let expected =
                    Duration::from_millis(if attempt == 2 { *delay_at_two } else { 2_000 });
                assert!(
                    matches!(cold_provision_failure(&ctx, error.clone()),
                    PhaseBError::RetryAfter(delay) if delay == expected),
                    "{error:?} at attempt {attempt} did not use {expected:?}"
                );
            }
            let stale = AdapterError::StaleFence { current_fence: 2 };
            assert!(matches!(
                cold_provision_failure(&ctx, stale),
                PhaseBError::CustodyLost
            ));
            let exhausted = AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
                RuntimeStartupFailureClass::ExitedBeforeServing,
                RuntimeStartupFailure::START_LIMIT,
            ));
            assert!(matches!(
                cold_provision_failure(&ctx, exhausted),
                PhaseBError::Fatal
            ));
            let rejected = AdapterError::Rejected("fixture".into());
            assert!(matches!(
                cold_provision_failure(&ctx, rejected),
                PhaseBError::Fatal
            ));
        }
    }
}
