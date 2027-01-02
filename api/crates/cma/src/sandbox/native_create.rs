//! Phase B of Sandbox creation under the admitted operation lease.

use std::time::Duration;

use cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_retry_delay_ms;
use cma_operation_runner::fenced_timeout::provision_cold_entry_rules::{
    provision_cold_entry, ColdEntryAction, ColdEntryObservation,
};
use cma_operation_runner::fenced_timeout::provision_provider_failure::{
    provision_provider_failure, CreateProviderError, CreateProviderFailure,
};
use cma_operation_runner::fenced_timeout::provision_sandbox::{
    execute_provision_sandbox, ProvisionSandboxPort,
};
use cma_operation_runner::fenced_timeout::provision_sandbox_rules::{
    provision_issuance, provision_roster, provision_sandbox_executes, ProvisionCredentialSource,
    ProvisionIssuanceAction, ProvisionIssuanceObservation, ProvisionRosterAction,
    ProvisionRosterObservation,
};
use layer2_core::operation_keys::DeterministicKeyTree;
use layer2_core::profiles::{AgentProfileSnapshot, WorkspaceLocation, WorkspaceProfileSnapshot};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::SandboxCredentialSource;
use layer2_core::sandbox::{Sandbox, SandboxCredentialAuthority, WarmSandbox};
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
use crate::sandbox::credential::CredentialMaterial;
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

impl PreparedCreateLineage {
    // formal: no decision — Borrow every field of the retained preparation.
    pub(crate) fn retained(&self) -> layer2_core::sandbox::PreparedLineageRef<'_> {
        layer2_core::sandbox::PreparedLineageRef {
            reserved: &self.reserved,
            ownership_operation: &self.ownership_operation,
            workspace_profile: &self.workspace_profile,
            agent_profile: &self.agent_profile,
        }
    }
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

#[path = "native_create/prepared_engine.rs"]
mod prepared_engine;
#[cfg(test)]
pub(in crate::sandbox) use prepared_engine::confirm_retained_lineage;
pub(in crate::sandbox) use prepared_engine::prepared_binding;

impl SandboxWorker {
    pub(in crate::sandbox) async fn execute_prepared_create(
        &self,
        store: &MongoSandboxStore,
        credentials: &ManagedSandboxCredentials,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<PreparedCreateReceipt, PhaseBError> {
        if self.prepared_create_engine_enabled() {
            return constructed(|| self.execute_prepared_create_engine(store, credentials, custody, ctx)).await;
        }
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

    // formal: blocked — Run the cold Create through the provision port. | timing and async effects | provision_sandbox_executes checks the exact admitted kind and phase before recording time. The Runner then orders the real storage, issuer and runtime effects. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install, sandbox::worker_tests::home_tests::preflight_takeover::outstanding_home_post_and_scoped_absence_never_grant_a_second_post
    pub(in crate::sandbox) async fn execute_cold_create(
        &self,
        store: &MongoSandboxStore,
        credentials: Option<&ManagedSandboxCredentials>,
        custody: &MongoSandboxCredentialStore,
        ctx: &OperationContext,
    ) -> Result<ColdCreateReceipt, PhaseBError> {
        if !self.config.provision_engine_enabled {
            return self
                .execute_legacy_cold_create(store, credentials, custody, ctx)
                .await;
        }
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

    async fn execute_legacy_cold_create(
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
    // formal: blocked — Read the admitted Agent revisions only after checking runtime support. | MongoDB and provider capabilities | provision_roster selects the next read and preserves the capability grant and ordered revisions. | sandbox::worker_tests::base_creation::profile_roster::cold_create_unresolved_pinned_revision_never_publishes_pause_eligible
    async fn pinned_agents(
        &self,
        store: &MongoSandboxStore,
        profile: &WorkspaceProfileSnapshot,
        ctx: &OperationContext,
    ) -> Result<Option<PinnedAgents>, PhaseBError> {
        use ProvisionRosterAction as Action;
        use ProvisionRosterObservation as Observation;

        let mut observation = Observation::Pins(profile.content.agent_profiles.len());
        loop {
            observation = match provision_roster(observation) {
                Action::Empty => return Ok(None),
                Action::ReadCapabilities => {
                    let capabilities = crate::sandbox::runtime_mapping::runtime_capabilities(
                        self.dependencies.adapter.capabilities(),
                    );
                    let conversation =
                        capabilities.supports(layer2_core::RuntimeCapability::Conversation);
                    Observation::Capabilities(capabilities, conversation)
                }
                Action::ReadRevisions(capabilities) => {
                    match store.read_pinned_agent_revisions(profile).await {
                        Ok(revisions) => Observation::Revisions(capabilities, revisions),
                        Err(layer2_core::sandbox::store::SandboxStoreError::Unavailable(_)) => {
                            Observation::Unavailable
                        }
                        Err(_) => Observation::Invalid,
                    }
                }
                Action::Ready(capabilities, revisions) => {
                    return Ok(Some(PinnedAgents {
                        capabilities,
                        revisions,
                    }))
                }
                Action::Retry => return Err(retry(ctx)),
                Action::Refuse => return Err(PhaseBError::Fatal),
            };
        }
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

    // formal: blocked — Read the exact admitted parent and cold Workspace. | Mongo majority read and admitted Workspace BSON decode | The Runner preserves absent parent as custody loss, every read error as the original bounded retry, and the exact admitted seed on success. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::cold_bootstrap_replays_one_claim_one_mint_one_install
    async fn admitted(&self) -> Result<(Sandbox, ColdWorkspaceSeed), PhaseBError> {
        let observed = self
            .store
            .read_cold_create_workspace(self.ctx)
            .await
            .map(|read| {
                read.map(|(parent, id, profile)| (parent, ColdWorkspaceSeed { id, profile }))
            });
        match provision_cold_entry(ColdEntryObservation::ParentRead(observed), self.ctx.attempt) {
            ColdEntryAction::Continue(parent, workspace) => Ok((parent, workspace)),
            ColdEntryAction::LoseCustody => Err(PhaseBError::CustodyLost),
            ColdEntryAction::RetryAfterMillis(delay) => {
                Err(PhaseBError::RetryAfter(Duration::from_millis(delay)))
            }
            _ => unreachable!("a parent read cannot request another entry gate"),
        }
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
        provision_credential_source(&parent.credential.source)
    }

    // formal: blocked — Issue through the admitted managed credential controller. | custody and issuer effects | provision_issuance selects the exact issuer and carries its first refusal to the original settlement. | sandbox::worker_tests::home_tests::preflight_takeover::cold_engine_uncertain_mint_settles_rollback_without_bootstrap
    async fn issue_managed(&self, parent: &Sandbox) -> Result<CredentialMaterial, PhaseBError> {
        use ProvisionIssuanceAction as Action;
        use ProvisionIssuanceObservation as Observation;

        let mut observed = Observation::Issuer(self.credentials);
        loop {
            observed = match provision_issuance::<_, _, _, ()>(observed) {
                Action::Issue(credentials) => Observation::Managed(
                    issue_create_credential(credentials, self.custody, parent, self.ctx).await,
                ),
                Action::Ready(material) => return Ok(material),
                Action::Settle(error) => {
                    return Err(create_issuance_refusal(self.store, self.ctx, error).await);
                }
                Action::MissingIssuer => return Err(PhaseBError::Fatal),
                Action::Retry => return Err(retry(self.ctx)),
            };
        }
    }

    // formal: blocked — Read generation one from the original admitted custody path. | custody effect | provision_issuance keeps the original material and retries absent or unavailable custody. | sandbox::worker_tests::execution_tests::b2_mongo_contracts::supplied_key_bootstrap_replays_without_issuer_or_mint_guard
    async fn read_provided(&self, parent: &Sandbox) -> Result<CredentialMaterial, PhaseBError> {
        let read = self.custody.get(&parent.id, 1).await;
        match provision_issuance::<(), _, (), _>(ProvisionIssuanceObservation::Supplied(read)) {
            ProvisionIssuanceAction::Ready(material) => Ok(material),
            ProvisionIssuanceAction::Retry => Err(retry(self.ctx)),
            _ => unreachable!("supplied custody can only return material or retry"),
        }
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

// formal: blocked — Project each admitted credential source to the corresponding Runner tag. | Layer 2 credential enum | The exact four projections feed provision_uses_issuer. | sandbox::worker::native_create::tests::provision_credential_source_keeps_every_admitted_route
fn provision_credential_source(source: &SandboxCredentialSource) -> ProvisionCredentialSource {
    match source {
        SandboxCredentialSource::Managed => ProvisionCredentialSource::Managed,
        SandboxCredentialSource::ManagedConnection { .. } => {
            ProvisionCredentialSource::ManagedConnection
        }
        SandboxCredentialSource::Provided { .. } => ProvisionCredentialSource::Provided,
        SandboxCredentialSource::Binding { .. } => ProvisionCredentialSource::Binding,
    }
}

// formal: no decision — Wrap the checked retry duration for the given attempt.
pub(super) fn retry(ctx: &OperationContext) -> PhaseBError {
    PhaseBError::RetryAfter(create_retry_delay(ctx.attempt))
}

// formal: blocked — Convert the already checked millisecond delay to Duration. | cross-crate rule | prepared_retry_delay_ms preserves the same four Create delays. | sandbox::worker::native_create::tests::create_retry_delay_caps_at_two_seconds_across_takeover
fn create_retry_delay(attempt: u32) -> Duration {
    Duration::from_millis(prepared_retry_delay_ms(attempt))
}

// formal: blocked — Classify the original provider reply before any diagnostic or retry. | AdapterError tag projection and existing diagnostic logger | The checked plan chooses the exact disposition; only the original classified branches emit the existing WorkerFailure trace. | sandbox::worker::native_create::tests::provider_failure_preserves_exact_create_disposition
pub(in crate::sandbox) fn provider_failure(
    ctx: &OperationContext,
    error: AdapterError,
) -> PhaseBError {
    let observed = match &error {
        AdapterError::PromptNotWritten(_) => CreateProviderError::PromptNotWritten,
        AdapterError::InputAuthorityUnavailable(_) => {
            CreateProviderError::InputAuthorityUnavailable
        }
        AdapterError::Unavailable(_) => CreateProviderError::Unavailable,
        AdapterError::DesktopStarting => CreateProviderError::DesktopStarting,
        AdapterError::DesktopFailed => CreateProviderError::DesktopFailed,
        AdapterError::NativeClaimNotReady(_) => CreateProviderError::NativeClaimNotReady,
        AdapterError::Rejected(_) => CreateProviderError::Rejected,
        AdapterError::InitializeWorkspaceDiscarded(_) => {
            CreateProviderError::InitializeWorkspaceDiscarded
        }
        AdapterError::AdmittedSandboxSpecDrift => CreateProviderError::AdmittedSandboxSpecDrift,
        AdapterError::NativePoolConfigurationDrift => {
            CreateProviderError::NativePoolConfigurationDrift
        }
        AdapterError::NativePoolBindingUidMismatch => {
            CreateProviderError::NativePoolBindingUidMismatch
        }
        AdapterError::NativePoolTargetWatermarkDrift => {
            CreateProviderError::NativePoolTargetWatermarkDrift
        }
        AdapterError::NativePoolTargetSuperseded => CreateProviderError::NativePoolTargetSuperseded,
        AdapterError::NativePoolDrainUnrecordedClaim => {
            CreateProviderError::NativePoolDrainUnrecordedClaim
        }
        AdapterError::NativePoolDrainAttachedMember => {
            CreateProviderError::NativePoolDrainAttachedMember
        }
        AdapterError::NativePoolDefinitionAbsent { .. } => {
            CreateProviderError::NativePoolDefinitionAbsent
        }
        AdapterError::AccessRevoked => CreateProviderError::AccessRevoked,
        AdapterError::StaleFence { .. } => CreateProviderError::StaleFence,
        AdapterError::SkillUpgradeRefused(_) => CreateProviderError::SkillUpgradeRefused,
        AdapterError::OperationIdentityConflict(_) => {
            CreateProviderError::OperationIdentityConflict
        }
        AdapterError::RuntimeLedgerHold(_) => CreateProviderError::RuntimeLedgerHold,
        AdapterError::RuntimeStartupHold(failure) => {
            CreateProviderError::RuntimeStartupHold(failure.consecutive)
        }
        AdapterError::AtCapacity(_) => CreateProviderError::AtCapacity,
        AdapterError::TransactionCleanupCapacityExhausted => {
            CreateProviderError::TransactionCleanupCapacityExhausted
        }
        AdapterError::RuntimeCapacity(_) => CreateProviderError::RuntimeCapacity,
        AdapterError::Unsupported(_) => CreateProviderError::Unsupported,
        AdapterError::RuntimeContractMismatch(_) => CreateProviderError::RuntimeContractMismatch,
        AdapterError::RuntimeTargetStartupExited(_) => {
            CreateProviderError::RuntimeTargetStartupExited
        }
    };
    match provision_provider_failure(observed, layer3_adapter::RuntimeStartupFailure::START_LIMIT) {
        CreateProviderFailure::CustodyLost => PhaseBError::CustodyLost,
        CreateProviderFailure::Fatal => PhaseBError::Fatal,
        CreateProviderFailure::LogRetry => {
            let _ = adapter_failure(error);
            retry(ctx)
        }
        CreateProviderFailure::LogFatal => {
            let _ = adapter_failure(error);
            PhaseBError::Fatal
        }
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
    fn provision_credential_source_keeps_every_admitted_route() {
        use cma_operation_runner::fenced_timeout::provision_sandbox_rules::provision_uses_issuer;
        use layer2_core::sandbox::{
            InitialServiceConnection, RepositoryCredentialRequirement, ServiceConnectionSelection,
        };

        let managed = SandboxCredentialSource::Managed;
        let connection = SandboxCredentialSource::ManagedConnection {
            initial: InitialServiceConnection {
                selection: ServiceConnectionSelection {
                    service: layer2_core::ids::ServiceId("fixture-service".into()),
                    connection_id: "fixture-connection".into(),
                },
                requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
                repository: "owner/repository".into(),
            },
        };
        let provided = SandboxCredentialSource::Provided {
            key_sha256: "a".repeat(64),
        };
        let binding = SandboxCredentialSource::Binding {
            binding_id: "fixture-binding".into(),
            tool_endpoint: None,
        };
        assert!(matches!(
            provision_credential_source(&managed),
            ProvisionCredentialSource::Managed
        ));
        assert!(matches!(
            provision_credential_source(&connection),
            ProvisionCredentialSource::ManagedConnection
        ));
        assert!(matches!(
            provision_credential_source(&provided),
            ProvisionCredentialSource::Provided
        ));
        assert!(matches!(
            provision_credential_source(&binding),
            ProvisionCredentialSource::Binding
        ));
        for source in [managed, connection, provided, binding] {
            assert_eq!(
                provision_uses_issuer(provision_credential_source(&source)),
                source.is_managed()
            );
        }
    }

    #[test]
    fn provider_failure_preserves_exact_create_disposition() {
        use layer3_adapter::{RuntimeStartupFailure, RuntimeStartupFailureClass};

        let hold = |count| {
            AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
                RuntimeStartupFailureClass::Terminated,
                count,
            ))
        };
        let ctx = OperationContext {
            sandbox_id: layer2_core::SandboxId("sbx-provider-fixture".into()),
            resource: super::super::fenced_timeout::OperationResource::Sandbox,
            lease: layer2_core::sandbox::lifecycle::ActiveOpLease::successor(
                None,
                "op-fixture".into(),
                MajorOpKind::ProvisionSandbox,
                "member-fixture".into(),
                0,
            )
            .unwrap(),
            owner_epoch: 1,
            runtime_generation: 1,
            attempt: 1,
            quiescence_target: super::super::fenced_timeout::QuiescenceTarget::Allocation {
                allocation_id: "allocation-fixture".into(),
                claim: None,
                controller: None,
            },
        };
        let limit = RuntimeStartupFailure::START_LIMIT;
        let cases = [
            (
                AdapterError::StaleFence { current_fence: 19 },
                PhaseBError::CustodyLost,
            ),
            (hold(limit), PhaseBError::Fatal),
            (hold(limit + 1), PhaseBError::Fatal),
            (
                hold(limit - 1),
                PhaseBError::RetryAfter(Duration::from_millis(500)),
            ),
            (
                AdapterError::Unavailable("fixture".into()),
                PhaseBError::RetryAfter(Duration::from_millis(500)),
            ),
            (
                AdapterError::NativePoolDefinitionAbsent {
                    pool: true,
                    template: false,
                },
                PhaseBError::RetryAfter(Duration::from_millis(500)),
            ),
            (
                AdapterError::TransactionCleanupCapacityExhausted,
                PhaseBError::RetryAfter(Duration::from_millis(500)),
            ),
            (AdapterError::Rejected("fixture".into()), PhaseBError::Fatal),
            (
                AdapterError::AtCapacity("fixture".into()),
                PhaseBError::Fatal,
            ),
            (AdapterError::AccessRevoked, PhaseBError::Fatal),
        ];
        #[derive(Clone, Default)]
        struct Output(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Output {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let output = Output::default();
        let writer = output.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let expected_log_count = [0, 0, 0, 1, 1, 1, 1, 1, 1, 1];
            for ((error, expected), count) in cases.into_iter().zip(expected_log_count) {
                output.0.lock().unwrap().clear();
                assert_eq!(provider_failure(&ctx, error), expected);
                let logged = output.0.lock().unwrap();
                let text = std::str::from_utf8(&logged).unwrap();
                assert_eq!(
                    text.matches("agent-sandbox runtime operation failed")
                        .count(),
                    count
                );
            }
        });
    }

    #[test]
    fn create_retry_delay_caps_at_two_seconds_across_takeover() {
        for (attempt, millis) in [(0, 250), (1, 500), (2, 1_000), (3, 2_000), (4, 2_000)] {
            assert_eq!(create_retry_delay(attempt), Duration::from_millis(millis));
        }
    }
}
