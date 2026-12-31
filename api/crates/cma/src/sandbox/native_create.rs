//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::Duration;

use cma_operation_runner::fenced_timeout::{
    create_prepared::{execute_prepared, PreparedCreatePort},
    create_prepared_rules::{prepared_create_executes, PreparedBinding, PreparedParentRuntime},
    provision_sandbox::{execute_provision_sandbox, ProvisionSandboxPort},
    provision_sandbox_rules::{provision_sandbox_executes, ProvisionCredentialSource},
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{AgentProfileSnapshot, WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::sandbox::{
    Sandbox, SandboxCredentialAuthority, SandboxCredentialSource, WarmSandbox,
};
use layer2_core::WorkspaceId;
use layer3_adapter::wire::v4::{
    BootstrapRuntimeResponse, PrepareAgentResourcesResponse, WorkspacePlan,
};
use layer3_adapter::{
    AdapterError, RuntimeAdoptionRequest, RuntimeHandle, RuntimeProvisionRequest, WorkspaceSource,
};

use super::fenced_timeout::{constructed, OperationContext, PhaseBError};
use super::initial_runtime::InitialRuntimePurpose;
use super::provision_timing::ProvisionTiming;
use super::support::{adapter_failure, issue_create_credential};
pub(crate) use super::support::{create_issuance_refusal, settle_create_credential};
use super::{with_confirmed_sandbox_receiver, SandboxWorker};
use crate::sandbox::credential::{
    CredentialError, CredentialMaterial, ManagedSandboxCredentials, SandboxCredentialCustody,
};
use crate::sandbox::runtime_mapping::sandbox_spec;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use cma_sandbox_ops::worker::prepared_create_rules::{
    create_failure, create_retry_millis, CreateFailure,
};

pub(crate) struct ColdCreateReceipt {
    pub(crate) parent: Sandbox,
    pub(crate) credential: SandboxCredentialAuthority,
    pub(crate) bootstrap: BootstrapRuntimeResponse,
    pub(in crate::sandbox) workspace: ColdWorkspaceSeed,
    pub(crate) pinned_agents: Option<PinnedAgents>,
}

impl ColdCreateReceipt {
    // formal: core — Borrow the original parent, admitted profile and exact provider publication. | cma_sandbox_ops::worker::cold_workspace_publication::ready_workspace
    pub(crate) fn ready_workspace(
        &self,
        at: &str,
    ) -> Result<layer2_core::sandbox::Workspace, layer2_core::sandbox::store::SandboxStoreError> {
        cma_sandbox_ops::worker::cold_workspace_publication::ready_workspace(
            &self.parent,
            &self.workspace.id,
            &self.workspace.profile,
            &self.bootstrap.receipt.default_workspace,
            at,
        )
    }
}

#[cfg(test)]
impl ColdCreateReceipt {
    pub(crate) fn for_publication_fixture(
        parent: layer2_core::sandbox::Sandbox,
        credential: layer2_core::sandbox::SandboxCredentialAuthority,
        bootstrap: layer3_adapter::wire::v4::BootstrapRuntimeResponse,
        workspace_id: layer2_core::WorkspaceId,
        profile: layer2_core::profiles::WorkspaceProfileSnapshot,
    ) -> Self {
        Self {
            parent,
            credential,
            bootstrap,
            workspace: ColdWorkspaceSeed {
                id: workspace_id,
                profile,
            },
            pinned_agents: None,
        }
    }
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

pub(crate) use cma_core_store::create_rollback::{
    CreateRollbackReceipt, CreateStartup, RollbackHome,
};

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

// formal: data — Borrow all five fields of the legacy runtime binding without interpreting them.
pub(in crate::sandbox) fn prepared_binding(
    binding: &layer2_core::sandbox::RuntimeBinding,
) -> PreparedBinding<'_> {
    PreparedBinding {
        handle: &binding.runtime_id,
        image: &binding.runtime_version,
        boot: binding.boot_id.as_deref(),
        generation: binding.provision_generation,
        bound_at: &binding.bound_at,
    }
}

struct PreparedCreateEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    credentials: &'a ManagedSandboxCredentials,
    custody: &'a MongoSandboxCredentialStore,
    ctx: &'a OperationContext,
    timing: ProvisionTiming,
}

struct ColdCreateEffects<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    credentials: Option<&'a ManagedSandboxCredentials>,
    custody: &'a MongoSandboxCredentialStore,
    ctx: &'a OperationContext,
    timing: ProvisionTiming,
}

impl ProvisionSandboxPort for ColdCreateEffects<'_> {
    type Parent = Sandbox;
    type Workspace = ColdWorkspaceSeed;
    type Roster = Option<PinnedAgents>;
    type Plan = WorkspacePlan;
    type Material = CredentialMaterial;
    type Bootstrapped = (
        Sandbox,
        SandboxCredentialAuthority,
        BootstrapRuntimeResponse,
    );
    type Receipt = ColdCreateReceipt;
    type Error = PhaseBError;

    fn lost_custody(&self) -> PhaseBError {
        PhaseBError::CustodyLost
    }

    async fn admitted(&self) -> Result<(Sandbox, ColdWorkspaceSeed), PhaseBError> {
        let (parent, id, profile) = self
            .store
            .read_cold_create_workspace(self.ctx)
            .await
            .map_err(|_| retry(self.ctx))?
            .ok_or(PhaseBError::CustodyLost)?;
        Ok((parent, ColdWorkspaceSeed { id, profile }))
    }

    async fn pinned_roster(
        &self,
        workspace: &ColdWorkspaceSeed,
    ) -> Result<Option<PinnedAgents>, PhaseBError> {
        self.worker
            .pinned_agents(self.store, &workspace.profile, self.ctx)
            .await
    }

    fn clone_depth(&self, parent: &Sandbox) -> (Option<u32>, u32) {
        (
            parent.work.execution.map(|execution| execution.clone_depth),
            self.worker.config.execution.clone_depth,
        )
    }

    fn plan(
        &self,
        workspace: &ColdWorkspaceSeed,
        clone_depth: u32,
    ) -> Result<WorkspacePlan, PhaseBError> {
        workspace.plan(clone_depth)
    }

    async fn bind(&self, parent: &Sandbox) -> Result<Option<Sandbox>, PhaseBError> {
        // Binding and mint custody both write the parent. A failed allocation
        // must leave the one credential dispatch available for recovery.
        crate::sandbox::home_native::COLD_CREATE_ALLOCATION
            .scope(
                (),
                self.worker
                    .bind_cold_runtime(self.store, self.ctx, parent.clone()),
            )
            .await
    }

    fn credential_source(&self, parent: &Sandbox) -> ProvisionCredentialSource {
        match &parent.credential.source {
            SandboxCredentialSource::Managed => ProvisionCredentialSource::Managed,
            SandboxCredentialSource::ManagedConnection { .. } => {
                ProvisionCredentialSource::ManagedConnection
            }
            SandboxCredentialSource::Provided { .. } => ProvisionCredentialSource::Provided,
            SandboxCredentialSource::Binding { .. } => ProvisionCredentialSource::Binding,
        }
    }

    async fn issue_managed(&self, parent: &Sandbox) -> Result<CredentialMaterial, PhaseBError> {
        let credentials = self.credentials.ok_or(PhaseBError::Fatal)?;
        match issue_create_credential(credentials, self.custody, parent, self.ctx).await {
            Ok(material) => Ok(material),
            Err(error) => Err(create_issuance_refusal(self.store, self.ctx, error).await),
        }
    }

    async fn read_provided(&self, parent: &Sandbox) -> Result<CredentialMaterial, PhaseBError> {
        // Provided keys are staged by admission and never cross the issuer boundary.
        self.custody
            .get(&parent.id, 1)
            .await
            .map_err(|_| retry(self.ctx))?
            .ok_or_else(|| retry(self.ctx))
    }

    async fn bootstrap(
        &self,
        plan: WorkspacePlan,
        material: CredentialMaterial,
        freshly_bound: Option<Sandbox>,
    ) -> Result<Self::Bootstrapped, PhaseBError> {
        self.worker
            .execute_cold_bootstrap_with_bound(self.store, self.ctx, plan, material, freshly_bound)
            .await
    }

    fn runtime_and_credential_ready(&mut self) {
        self.timing.completed("cold_runtime_and_credential_ready");
    }

    fn bootstrap_confirmed(&mut self) {
        self.timing.completed("cold_bootstrap_confirmed");
    }

    fn receipt(
        &self,
        (parent, credential, bootstrap): Self::Bootstrapped,
        workspace: ColdWorkspaceSeed,
        pinned_agents: Option<PinnedAgents>,
    ) -> ColdCreateReceipt {
        ColdCreateReceipt {
            parent,
            credential,
            bootstrap,
            workspace,
            pinned_agents,
        }
    }
}

impl PreparedCreatePort for PreparedCreateEffects<'_> {
    type Parent = Sandbox;
    type Lineage = PreparedCreateLineage;
    type Inspection = RuntimeAdoptionRequest;
    type Material = CredentialMaterial;
    type IssuanceError = CredentialError;
    type Receipt = PreparedCreateReceipt;
    type Error = PhaseBError;

    async fn parent(&self) -> Result<Sandbox, PhaseBError> {
        self.store
            .read_executing_create(self.ctx)
            .await
            .map_err(|_| retry(self.ctx))?
            .ok_or(PhaseBError::CustodyLost)
    }

    async fn owned(&self, parent: &Sandbox) -> Result<Option<PreparedCreateLineage>, PhaseBError> {
        self.store
            .read_owned_prepared_create(parent)
            .await
            .map_err(|_| retry(self.ctx))
    }

    fn missing_preparation(&self) -> PhaseBError {
        PhaseBError::Fatal
    }

    fn prepare_inspection(&self, parent: &Sandbox) -> Result<RuntimeAdoptionRequest, PhaseBError> {
        let binding = parent.runtime.as_ref().ok_or(PhaseBError::Fatal)?;
        let handle = RuntimeHandle::new(&binding.runtime_id);
        let spec = sandbox_spec(parent, &self.worker.config.deployment_id)
            .map_err(|error| provider_failure(self.ctx, error))?;
        Ok(
            RuntimeAdoptionRequest::new(self.ctx.runtime_generation, handle, spec)
                .with_expected_image(&binding.runtime_version),
        )
    }

    async fn inspect(
        &self,
        parent: &Sandbox,
        request: &RuntimeAdoptionRequest,
    ) -> Result<(), PhaseBError> {
        let observed = self
            .worker
            .dependencies
            .adapter
            .inspect_runtime(request)
            .await
            .map_err(|error| provider_failure(self.ctx, error))?
            .ok_or_else(|| retry(self.ctx))?;
        crate::sandbox::runtime_attachment::validate_bound_inspection(
            parent,
            self.ctx.runtime_generation,
            &observed,
        )
        .map_err(|error| provider_failure(self.ctx, error))?;
        if !observed.status.as_ref().is_some_and(|status| {
            cma_sandbox_ops::rules::recovery_status_ready(
                status.restore_pending,
                status.installation_ready,
            )
        }) {
            return Err(PhaseBError::Fatal);
        }
        Ok(())
    }

    async fn mint(&self, parent: &Sandbox) -> Result<CredentialMaterial, CredentialError> {
        issue_create_credential(self.credentials, self.custody, parent, self.ctx).await
    }

    async fn settle(
        &self,
        inspected: Result<(), PhaseBError>,
        material: Result<CredentialMaterial, CredentialError>,
    ) -> Result<CredentialMaterial, PhaseBError> {
        settle_create_credential(self.store, self.ctx, inspected, Ok(material))
            .await
            .map(|((), material)| material)
    }

    fn runtime<'a>(&self, parent: &'a Sandbox) -> PreparedParentRuntime<'a> {
        PreparedParentRuntime {
            revision: parent.revision,
            runtime: parent.runtime.as_ref().map(prepared_binding),
        }
    }

    fn retry(&self) -> PhaseBError {
        retry(self.ctx)
    }

    fn confirm_lineage(
        &self,
        parent: &Sandbox,
        current: &Sandbox,
        lineage: &PreparedCreateLineage,
        held: Option<PreparedCreateLineage>,
    ) -> Result<(), PhaseBError> {
        if held.as_ref() != Some(lineage)
            || current.owner != parent.owner
            || current.origin != parent.origin
            || current.profile != parent.profile
            || current.lifecycle.home != parent.lifecycle.home
        {
            return Err(PhaseBError::CustodyLost);
        }
        Ok(())
    }

    async fn prepare_resources(
        &self,
        current: Sandbox,
        lineage: PreparedCreateLineage,
        inspection: &RuntimeAdoptionRequest,
        material: CredentialMaterial,
    ) -> Result<PreparedCreateReceipt, PhaseBError> {
        let authority = material.authority.clone();
        let credential = super::initial_runtime::bootstrap_credential(&current, material)?;
        let request = crate::sandbox::native_prepared::prepared_create_request(
            &current,
            &lineage.reserved,
            self.ctx,
            credential,
        )
        .map_err(|error| provider_failure(self.ctx, error))?;
        let identity = &request
            .provenance
            .as_ref()
            .ok_or(PhaseBError::Fatal)?
            .runtime;
        let handle = &inspection.handle;
        let resources = with_confirmed_sandbox_receiver(
            self.ctx,
            handle,
            identity,
            self.worker
                .dependencies
                .adapter
                .prepare_agent_resources(handle, &request),
        )
        .await
        .map_err(|_| retry(self.ctx))?
        .ok_or(PhaseBError::CustodyLost)?
        .map_err(|error| provider_failure(self.ctx, error))?;
        let branch = crate::sandbox::native_prepared::prepared_worktree_branch(current.id.as_str());
        crate::sandbox::native_prepared::verify_prepared_create_receipt(
            &request, &resources, &branch,
        )
        .map_err(|_| PhaseBError::Fatal)?;
        Ok(PreparedCreateReceipt {
            parent: current,
            lineage,
            credential: authority,
            resources,
        })
    }

    fn runtime_ready(&mut self) {
        self.timing.completed("prepared_runtime_ready");
    }

    fn resources_confirmed(&mut self) {
        self.timing.completed("prepared_resources_confirmed");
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
        if !prepared_create_executes(ctx.lease.op_kind, ctx.lease.phase) {
            return Err(PhaseBError::CustodyLost);
        }
        let mut effects = PreparedCreateEffects {
            worker: self,
            store,
            credentials,
            custody,
            ctx,
            timing: ProvisionTiming::new(),
        };
        let effects = &mut effects;
        constructed(move || execute_prepared(effects)).await
    }

    pub(in crate::sandbox) async fn execute_cold_create(
        &self,
        store: &MongoSandboxStore,
        credentials: Option<&ManagedSandboxCredentials>,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        if !provision_sandbox_executes(ctx.lease.op_kind, ctx.lease.phase) {
            return Err(PhaseBError::CustodyLost);
        }
        let mut effects = ColdCreateEffects {
            worker: self,
            store,
            credentials,
            custody,
            ctx,
            timing: ProvisionTiming::new(),
        };
        let effects = &mut effects;
        constructed(move || execute_provision_sandbox(effects, ctx.lease.op_kind, ctx.lease.phase))
            .await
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

fn create_retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(create_retry_millis(attempt))
}

pub(in crate::sandbox) fn provider_failure(
    ctx: &OperationContext,
    error: AdapterError,
) -> PhaseBError {
    let stale = matches!(&error, AdapterError::StaleFence { .. });
    let startup_exhausted = matches!(&error, AdapterError::RuntimeStartupHold(failure)
        if failure.consecutive >= layer3_adapter::RuntimeStartupFailure::START_LIMIT);
    let retryable = !stale && !startup_exhausted && adapter_failure(error).is_retryable();
    match create_failure(stale, startup_exhausted, retryable) {
        CreateFailure::CustodyLost => PhaseBError::CustodyLost,
        CreateFailure::Fatal => PhaseBError::Fatal,
        CreateFailure::Retry => retry(ctx),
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
}
