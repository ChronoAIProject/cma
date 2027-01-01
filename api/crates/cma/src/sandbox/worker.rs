use std::collections::HashSet;
#[cfg(test)]
use std::future::Future;
#[cfg(test)]
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(test)]
use std::time::SystemTime;

use layer2_core::agent_ownership::WorkScope;
#[cfg(test)]
use layer2_core::profiles::WorkspaceProfileRef;
use layer2_core::sandbox::store::{SandboxLifecycleStore, SandboxStoreError};
use layer2_core::sandbox::{Sandbox, SandboxPolicySource};
use layer2_core::SandboxId;
#[cfg(test)]
use layer3_adapter::RuntimeHandle;
use layer3_adapter::SandboxAdapter;

use crate::agent_manager::takeover::{RenewableSandboxReceiver, SandboxOperationAuthority};

use super::credential::SandboxCredentialController;
use super::funding::SandboxFundingAdapter;
use super::live_agents::LiveAgentRegistry;

#[cfg(test)]
use layer2_core::sandbox::SandboxPolicy;

pub(crate) mod credential_rotation;
#[path = "worker/execute_ports.rs"]
mod execute;
#[path = "execution.rs"]
pub(crate) mod execution;
#[path = "fenced_timeout.rs"]
pub(crate) mod fenced_timeout;
#[path = "worker/home_ports.rs"]
mod home;
mod initial_runtime;
#[cfg(test)]
mod install_failure;
pub(super) mod lifecycle {
    use super::SandboxWorker;

    use cma_sandbox_ops::worker::lifecycle::{conversations, publish_active};
    use layer2_core::sandbox::{store::SandboxStore, Agent, Sandbox, SandboxStoreError};

    #[cfg(test)]
    #[path = "conversations_tests.rs"]
    mod conversations_tests;
    #[path = "home_recovery_ports.rs"]
    mod home_recovery;
    #[path = "../../native_pause_revive.rs"]
    pub(in crate::sandbox) mod native_pause_revive;
    mod pause;
    pub(in crate::sandbox) mod reopen_output;
    pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::reopen_owned;
    pub(in crate::sandbox) mod support {
        pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::{
            reopen_publication::retained_reopen_agent_mutations,
            support::{
                model_error, retained_phase_b_error, retained_scope_error, retained_store_error,
                RetainedEffectError,
            },
        };
    }
    #[path = "unpublished_recovery_ports.rs"]
    mod unpublished_recovery;

    pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::conversations::DispatchedRetainedReopen;

    impl SandboxWorker {
        // formal: core — Read the same Store roster for this Sandbox. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents
        async fn lifecycle_agents(
            &self,
            sandbox: &Sandbox,
        ) -> Result<Vec<Agent>, SandboxStoreError> {
            let store = self.dependencies.store.as_ref();
            let sandbox_id = &sandbox.id;
            cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents(sandbox, |page| async move {
                store.sandbox_agents(sandbox_id, &page).await
            })
            .await
        }

        // formal: core — Read and compare the current lifecycle state from the same Store. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches
        async fn lifecycle_state_matches(
            &self,
            expected: &Sandbox,
        ) -> Result<bool, SandboxStoreError> {
            cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches(
                expected,
                SandboxStore::get_sandbox(self.dependencies.store.as_ref(), &expected.id),
            )
            .await
        }
    }
}
pub(crate) use lifecycle::reopen_owned::belongs_to_sandbox_reopen;
#[path = "native_create.rs"]
pub(crate) mod native_create;
use cma_sandbox_ops::worker::provision_timing;
mod provisioning;
pub(crate) mod retirement;
#[cfg(test)]
mod retry_test_adapters;
#[path = "worker/scheduling_ports.rs"]
mod scheduling;
#[cfg(test)]
pub(in crate::sandbox) use scheduling::receiver_authority::with_fixture_receiver_scope;
pub(in crate::sandbox) use scheduling::receiver_authority::{
    image_update_replay_permit, pause_suspend_replay_permit, require_sandbox_provider_placement,
    revive_resume_replay_permit, stopped_sandbox_provider, with_confirmed_sandbox_receiver,
};
mod support;

pub(crate) use cma_sandbox_ops::worker::credential_policy::{
    CREDENTIAL_EXPIRY_MARGIN, CREDENTIAL_ROTATION_AGE,
};
const DEFAULT_LEASE: Duration = Duration::from_secs(15 * 60);
const DEFAULT_RETRY: Duration = Duration::from_secs(30);
const WORK_BATCH_SIZE: u16 = 50;
#[cfg(test)]
pub(crate) const AGENTS_STOPPING_DETAIL: &str = "sandbox agents are still stopping";

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum SandboxDependencyError {
    #[error("sandbox agents are still stopping")]
    AgentsStopping,
    #[error("dependency is temporarily unavailable: {0}")]
    Transient(String),
    #[error("requested resources are unavailable: {0}")]
    ResourceQuota(String),
    #[error("dependency rejected lifecycle data: {0}")]
    Validation(String),
    #[error("dependency rejected lifecycle authority: {0}")]
    Security(String),
}

#[cfg(test)]
#[async_trait::async_trait]
pub(crate) trait ProfileWorkspaceProvisioner: Send + Sync {
    /// The durable workspace worker validates current parent and runtime
    /// authority itself. Other provisioners retain the caller's adoption check.
    fn requires_runtime_adoption(&self) -> bool {
        true
    }

    async fn create_profile_workspace(
        &self,
        sandbox: &Sandbox,
        runtime: &RuntimeHandle,
        profile: &WorkspaceProfileRef,
        index: u16,
        operation_id: &str,
    ) -> Result<(), SandboxDependencyError>;
}

#[async_trait::async_trait]
pub(crate) trait SandboxReceiverCustody: Send + Sync {
    /// Return the exact receiver after proving this live claim again following
    /// the acknowledgement, or prove that a cold Create has no dispatch.
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &fenced_timeout::OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError>;

    fn dispatch_confirmed(&self, claim: &fenced_timeout::OperationContext) {
        crate::sandbox::scoped_sandbox_effects::trace_dispatch(claim, "custody_confirmed");
    }

    /// An absent historical epoch is passed as zero. The implementation must
    /// durably establish a positive epoch before returning receiver custody.
    async fn confirm_active_credential_receiver(
        &self,
        _scope: &WorkScope<'_>,
        _sandbox: &Sandbox,
        _owner_epoch: u64,
    ) -> Result<Option<credential_rotation::CredentialReceiverProof>, SandboxStoreError> {
        Ok(None)
    }
}

/// Custody of the Sandbox receiver that Workspace mutations present. It
/// confirms the receiver with the grant its renewal must prove again, and
/// renews it at that grant while a mutation runs. Only custody that does both
/// is installed for Workspace mutations.
#[async_trait::async_trait]
pub(crate) trait WorkspaceReceiverCustody: Send + Sync {
    /// Confirm the Sandbox receiver immediately before one Workspace mutation:
    /// an Active Sandbox's independent receiver, or the receiver of the Create
    /// operation that bootstraps a Provisioning Sandbox. A runtime admits
    /// Workspace mutations only from the Sandbox owner it acknowledged.
    async fn confirm_renewable_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        sandbox: &Sandbox,
    ) -> Result<Option<RenewableSandboxReceiver>, SandboxStoreError>;

    /// Renew `receiver` at its pinned epoch before `previous`, the deadline
    /// already acknowledged, and return its new deadline. `None` when the
    /// pinned grant was not proved both before and after the confirmation.
    async fn renew_workspace_receiver(
        &self,
        scope: &WorkScope<'_>,
        receiver: &RenewableSandboxReceiver,
        previous: tokio::time::Instant,
    ) -> Result<Option<tokio::time::Instant>, SandboxStoreError>;
}

pub(crate) struct SandboxWorkerDependencies {
    pub store: Arc<dyn SandboxLifecycleStore>,
    pub adapter: Arc<dyn SandboxAdapter>,
    pub credentials: Arc<dyn SandboxCredentialController>,
    #[cfg(test)]
    pub workspaces: Arc<dyn ProfileWorkspaceProvisioner>,
    pub registry: Arc<LiveAgentRegistry>,
}

#[derive(Clone)]
pub(crate) struct SandboxWorkerConfig {
    pub renewable_work: bool,
    pub work_retry_policy_enabled: bool,
    pub native_create_retry_enabled: bool,
    pub native_home_readiness_recheck_enabled: bool,
    pub reopen_output_refusal_enabled: bool,
    pub park_runtime_update_sandbox: Option<SandboxId>,
    pub home_policy: Option<layer3_adapter::HomeVolumePolicy>,
    pub execution: layer2_core::sandbox::ProvisioningExecution,
    pub holder: String,
    pub deployment_id: String,
    /// Fixed default for fixtures composed without a released authority.
    pub runtime_version: String,
    /// The process's released default for new provisioning, when composed.
    pub released: Option<Arc<dyn layer3_adapter::ReleasedRuntimeSource>>,
    pub lease_duration: Duration,
    pub retry_delay: Duration,
    pub policy: Arc<dyn SandboxPolicySource>,
}

impl SandboxWorkerConfig {
    #[cfg(test)]
    pub fn new(
        holder: impl Into<String>,
        deployment_id: impl Into<String>,
        runtime_version: impl Into<String>,
        policy: SandboxPolicy,
    ) -> Self {
        Self::with_policy_source(holder, deployment_id, runtime_version, Arc::new(policy))
    }

    pub fn with_policy_source(
        holder: impl Into<String>,
        deployment_id: impl Into<String>,
        runtime_version: impl Into<String>,
        policy: Arc<dyn SandboxPolicySource>,
    ) -> Self {
        Self {
            renewable_work: false,
            home_policy: None,
            work_retry_policy_enabled: false,
            native_create_retry_enabled: false,
            native_home_readiness_recheck_enabled: false,
            reopen_output_refusal_enabled: false,
            park_runtime_update_sandbox: None,
            execution: Default::default(),
            holder: holder.into(),
            deployment_id: deployment_id.into(),
            runtime_version: runtime_version.into(),
            released: None,
            lease_duration: DEFAULT_LEASE,
            retry_delay: DEFAULT_RETRY,
            policy,
        }
    }

    pub fn with_replicas(mut self, enabled: bool) -> Self {
        self.renewable_work = enabled;
        if enabled {
            self.lease_duration =
                Duration::from_secs(layer2_core::sandbox::store::WORK_LEASE_SECONDS);
        }
        self
    }

    pub fn with_execution(
        mut self,
        execution: layer2_core::sandbox::ProvisioningExecution,
    ) -> Self {
        self.execution = execution;
        if !self.renewable_work {
            self.lease_duration = self.lease_duration.max(Duration::from_secs(
                layer3_adapter::DEFAULT_TOTAL_TIMEOUT_SECONDS + 60,
            ));
        }
        self
    }

    /// Share the process's released-default authority instead of a fixed pin.
    pub(crate) fn with_released_runtime(
        mut self,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    ) -> Self {
        self.released = Some(released);
        self
    }

    /// One release for an operation, when this worker has a released authority.
    pub(crate) fn release(&self) -> Option<layer3_adapter::ReleasedRuntime> {
        self.released.as_ref().map(|released| released.snapshot())
    }

    /// One release for a provisioning: the snapshot that renders it and the
    /// version recorded for `spec`, which keeps any image it already names.
    pub(crate) fn release_for(
        &self,
        spec: &layer3_adapter::SandboxSpec,
    ) -> (Option<layer3_adapter::ReleasedRuntime>, String) {
        let released = self.release();
        let version = spec
            .runtime_image
            .clone()
            .unwrap_or_else(|| self.default_version(released.as_ref()));
        (released, version)
    }

    /// The agent-lane default named by `release`, or the fixed fixture default.
    pub(crate) fn default_version(
        &self,
        release: Option<&layer3_adapter::ReleasedRuntime>,
    ) -> String {
        release.map_or_else(
            || self.runtime_version.clone(),
            |released| released.agent.clone(),
        )
    }

    pub fn with_home_policy(mut self, policy: Option<layer3_adapter::HomeVolumePolicy>) -> Self {
        self.home_policy = policy;
        self
    }

    pub(crate) fn with_native_create_retry(mut self, enabled: bool) -> Self {
        self.native_create_retry_enabled = enabled;
        self
    }

    pub(crate) fn with_work_retry_policy(mut self, enabled: bool) -> Self {
        self.work_retry_policy_enabled = enabled;
        self
    }
}

#[derive(Default)]
struct ScopedInFlight(Mutex<HashSet<SandboxId>>);

struct ClaimSlot<'a> {
    worker: &'a ScopedInFlight,
    id: &'a SandboxId,
}

impl ScopedInFlight {
    fn reserve<'a>(&'a self, id: &'a SandboxId) -> Option<ClaimSlot<'a>> {
        let mut current = self.0.lock().expect("Sandbox dispatch reservation");
        current
            .insert(id.clone())
            .then(|| ClaimSlot { worker: self, id })
    }
}

impl Drop for ClaimSlot<'_> {
    fn drop(&mut self) {
        self.worker
            .0
            .lock()
            .expect("Sandbox dispatch reservation")
            .remove(self.id);
    }
}

pub(crate) struct SandboxWorker {
    scoped_operations: std::sync::OnceLock<Arc<dyn scheduling::ScopedSandboxOperations>>,
    scoped_inflight: ScopedInFlight,
    sealed_retirements: std::sync::OnceLock<scheduling::SealedRetirements>,
    lifecycle_renewal: std::sync::OnceLock<Arc<layer2_core::agent_ownership::OwnershipCoordinator>>,
    managed_maintenance: std::sync::OnceLock<credential_rotation::ManagedMaintenance>,
    credential_receiver: std::sync::OnceLock<scheduling::RegisteredCredentialReceiver>,
    warm_pool_v2: std::sync::OnceLock<Arc<super::provision_pool_v2::ProvisionPoolV2Deps>>,
    dependencies: SandboxWorkerDependencies,
    config: SandboxWorkerConfig,
    funding: Arc<dyn SandboxFundingAdapter>,
}

impl SandboxWorker {
    pub(crate) fn install_warm_pool_v2(
        &self,
        deps: Arc<super::provision_pool_v2::ProvisionPoolV2Deps>,
    ) {
        let _ = self.warm_pool_v2.set(deps);
    }

    #[cfg(test)]
    pub fn new(dependencies: SandboxWorkerDependencies, config: SandboxWorkerConfig) -> Arc<Self> {
        Self::new_with_funding(
            dependencies,
            config,
            Arc::new(super::funding::NoopFundingAdapter),
        )
    }

    pub fn new_with_funding(
        dependencies: SandboxWorkerDependencies,
        config: SandboxWorkerConfig,
        funding: Arc<dyn SandboxFundingAdapter>,
    ) -> Arc<Self> {
        Arc::new(Self {
            scoped_operations: std::sync::OnceLock::new(),
            scoped_inflight: ScopedInFlight::default(),
            sealed_retirements: std::sync::OnceLock::new(),
            lifecycle_renewal: std::sync::OnceLock::new(),
            managed_maintenance: std::sync::OnceLock::new(),
            credential_receiver: std::sync::OnceLock::new(),
            warm_pool_v2: std::sync::OnceLock::new(),
            dependencies,
            config,
            funding,
        })
    }
}

#[cfg(test)]
#[path = "worker_tests/base_failures.rs"]
pub(in crate::sandbox) mod base_failures;
#[cfg(test)]
mod diagnostics;
#[cfg(test)]
pub(crate) use super::worker_tests::exercise_scoped_sandbox_discovery_after_lost_wake;
