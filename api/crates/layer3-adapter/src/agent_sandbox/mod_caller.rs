//! Direct, ownership-confined integration with the infra-owned agent-sandbox API.
//! The controller creates Pods; CMA submits and observes only its own resources.

#[path = "allocation_dispatch_caller.rs"]
mod allocation_dispatch;
pub(crate) use allocation_dispatch::single_create_request;
#[path = "allocation_rollback_caller.rs"]
mod allocation_rollback;
#[path = "assignment_caller.rs"]
mod assignment;
#[path = "connection_caller.rs"]
pub(crate) mod connection;
mod create_outcome {
    use super::connection::MetadataPreDispatchError;
    use cma_sandbox_adapter::{CreateDisposition, CreatePolicy};

    // formal: core — Classify the same provider result with this transport's pre-dispatch error identity. | cma_sandbox_adapter::create_outcome::outcome
    pub(super) fn outcome<T>(policy: CreatePolicy, result: &kube::Result<T>) -> CreateDisposition {
        cma_sandbox_adapter::create_outcome::outcome::<T, MetadataPreDispatchError>(policy, result)
    }

    #[cfg(test)]
    #[path = "tests.rs"]
    mod tests;
}
#[path = "funding_caller.rs"]
pub(crate) mod funding;
#[path = "idle_bootstrap_caller.rs"]
mod idle_bootstrap;
#[path = "lifecycle_caller.rs"]
mod lifecycle;
#[path = "metric_candidates_caller.rs"]
mod metric_candidates;
#[path = "metric_observation_caller.rs"]
mod metric_observation;
pub use cma_sandbox_adapter::metric_candidates::{MetricCandidate, MetricCandidates};
#[path = "model_caller.rs"]
mod model;
pub use cma_sandbox_adapter::metric_observation::{MetricIdentity, MetricRuntime};
use cma_sandbox_adapter::capacity;
#[path = "claim_guard_caller.rs"]
mod claim_guard;
mod discovery;
#[path = "native_assignment_caller.rs"]
mod native_assignment;
pub(crate) use capacity::RuntimePermit;
pub use capacity::RuntimePermitKind;
pub use cma_sandbox_adapter::capacity_model::RuntimeWorkloadScope;
pub use capacity::{
    RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimeCapacityFailure, RuntimeCapacityReason,
    RuntimeWorkloadClass,
};
pub use claim_guard::NativeClaimGuardReason;
#[path = "retirement_caller.rs"]
mod retirement;
pub use claim_guard::with_initial_native_home_readiness_recheck;

/// Compatibility wrapper that retains the Layer 3 error type.
#[derive(Default)]
pub struct NativeReadinessObservation(
    cma_sandbox_adapter::readiness_observation::NativeReadinessObservation,
);

impl NativeReadinessObservation {
    // formal: core — Forward the original read to the native readiness observation. | cma_sandbox_adapter::agent_sandbox::readiness_observation::pending_after_read
    pub async fn observe<T>(
        &self,
        operation: impl Future<Output = Result<Option<T>>>,
    ) -> Result<Option<T>> {
        self.0.observe(operation).await
    }

    // formal: core — Map the actual readiness observation to the original Layer 3 refusal. | cma_sandbox_adapter::agent_sandbox::readiness_observation::readiness_timeout
    pub fn timeout(&self) -> AdapterError {
        AdapterError::NativeClaimNotReady(
            self.0.timeout(NativeClaimGuardReason::Pending, NativeClaimGuardReason::TimedOut),
        )
    }

    // formal: no decision — Forward the watcher observation without changing it.
    fn set_pending(&self, pending: bool) {
        self.0.set_pending(pending);
    }
}
#[path = "native_runtime_proof_caller.rs"]
mod native_runtime_proof;
#[path = "receiver_incarnation_caller.rs"]
mod receiver_incarnation;
pub(crate) use native_runtime_proof::NativeRuntimeProof;
pub(crate) use pool::NativeHomeRevision;
#[path = "nonexecuting_caller.rs"]
mod nonexecuting;
use cma_sandbox_adapter::observation;
#[cfg(test)]
use cma_sandbox_adapter::pods;
#[path = "pool/mod_caller.rs"]
mod pool;
#[path = "pool_runtime_caller.rs"]
mod pool_runtime;
pub(crate) use cma_sandbox_adapter::provision_timing;
#[path = "resume_placement_caller.rs"]
mod resume_placement;
pub(crate) use cma_sandbox_adapter::resume_timing;
#[path = "runtime_recovery_caller.rs"]
mod runtime_recovery;
#[path = "runtime_stream_caller.rs"]
mod runtime_stream;
#[path = "startup_termination_caller.rs"]
mod startup_termination;
#[path = "suspension_caller.rs"]
mod suspension;
use cma_sandbox_adapter::target_startup;
pub(crate) use startup_termination::{startup_boot_identity, startup_incarnation};
pub(crate) use target_startup::TargetStartupExpectation;
#[path = "upgrade_caller.rs"]
mod upgrade;
#[path = "watch_ready_caller.rs"]
mod watch_ready;
pub use crate::{RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade};

use crate::{AdapterError, HomeVolumeScope, Result, RuntimeHandle};
use k8s_openapi::api::core::v1::{PersistentVolumeClaim, Pod};
use kube::api::{DynamicObject, ListParams};
use kube::core::{ApiResource, GroupVersionKind};
use kube::{Api, Client, ResourceExt};
use std::{collections::BTreeSet, future::Future};

pub use connection::{
    resolve_kubernetes_connection, NativeKubernetesConnection, RemoteKubernetesAuth,
    RemoteKubernetesConfig,
};
pub(crate) use model::{handle, parse_handle, ready};
pub use model::{native_member_identity, AgentSandboxConfig, PodBinding};
pub use cma_runtime_wire::agent_sandbox::network_policy::NativeTemplateNetworkPolicy;
pub use pool::{initialize_metrics, NativeFsGroupChangePolicy, NativePoolPodPolicy};
pub use pool::{
    isolation_profile_sha256, static_network_policy_name, unrestricted_isolation_profile_sha256,
    v2_claim_name, AbortedClaimAbsence, AbortedClaimCheckpoint, CachedPoolView, CachedStaticNetPol,
    DetachedHomeAuthority, MockNativePoolControlV2, MockWarmPoolAdapter, MockWarmPoolFault,
    NativePoolControlV2, PoolFenceMetadata, PoolProjection, PoolReconcileSpec, PoolReflectorCache,
    PoolReflectorHandle, PoolRemovalStatus, ReflectorHealth, StaticNetworkPolicyReceipt,
    V2ClaimFence, V2ClaimRequest, STATIC_NETPOL_DIGEST_ANNOTATION, STATIC_NETPOL_LABEL,
};
pub use pool::{
    AgentSandboxPools, NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolSpec,
    NativePoolSpecValidation, NativePoolStatus,
};
pub use pool::{
    NativeHomeSnapshotObservation, NativeHomeSnapshotRequest, NativeHomeSnapshotSource,
};
pub use pool::{NativeHomeVolumes, NativePoolHomeOrigin};
pub use pool::{NativePoolCleanup, NativePoolMember};
pub use pool::{NativePoolConfiguration, NativePoolControl};
pub use pool::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
pub(crate) use pool::{NATIVE_HOME_ANNOTATION, NATIVE_HOME_REQUEST_LABEL};
pub use relay_readiness_retry::with_initial_relay_readiness_retry;
pub use runtime_stream::RuntimeStream;
#[path = "relay_readiness_retry_caller.rs"]
pub(crate) mod relay_readiness_retry;
pub(crate) use runtime_stream::RuntimeStreamKind;
pub(crate) use cma_sandbox_adapter::OWNER_LABEL;
const RUNTIME_LABEL: &str = "cma/runtime-name";
use cma_sandbox_adapter::sandbox_model::SPEC_ANNOTATION;

pub(crate) enum WaitReadyOutcome {
    Ready((DynamicObject, Pod, PodBinding)),
    TargetStartupExited(crate::RuntimeTargetStartupExit),
    WaitingBlocked {
        reason: &'static str,
        boot: Option<String>,
        termination: Option<crate::runtime_startup::StartupTermination>,
    },
}

#[derive(Clone)]
pub struct AgentSandboxClient {
    client: Client,
    resume_attachments: Option<resume_placement::AttachmentReader>,
    pools: std::sync::Arc<AgentSandboxPools>,
    sandboxes: Api<DynamicObject>,
    pods: Api<Pod>,
    claims: Api<PersistentVolumeClaim>,
    config: AgentSandboxConfig,
    scope: HomeVolumeScope,
    native_home_scope: HomeVolumeScope,
    legacy_home_scope: HomeVolumeScope,
    staging_startup_failure: Option<crate::runtime_bootstrap::StagingStartupFailure>,
    suspend_handoff: std::sync::Arc<suspension::SuspendHandoff>,
    pub(crate) runtime_capacity: std::sync::Arc<RuntimeCapacityAuthority>,
    #[cfg(test)]
    stream_teardown_barrier: runtime_stream::TeardownBarrierSlot,
}

impl AgentSandboxClient {
    pub fn with_staging_startup_failure(
        mut self,
        fault: Option<crate::runtime_bootstrap::StagingStartupFailure>,
    ) -> Self {
        self.staging_startup_failure = fault;
        self
    }

    pub(crate) fn shares_runtime_authority(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.pools, &other.pools)
            && std::sync::Arc::ptr_eq(&self.runtime_capacity, &other.runtime_capacity)
            && self.config == other.config
            && self.native_home_scope == other.native_home_scope
            && self.staging_startup_failure == other.staging_startup_failure
    }

    pub async fn infer(config: AgentSandboxConfig) -> Result<Self> {
        let connection = resolve_kubernetes_connection(None).await?;
        Self::new(connection.client, config, &connection.authority)
    }

    pub fn new(client: Client, config: AgentSandboxConfig, authority: &str) -> Result<Self> {
        Self::new_with_capacity(client, config, authority, RuntimeCapacityConfig::default())
    }

    pub fn new_with_capacity(
        client: Client,
        config: AgentSandboxConfig,
        authority: &str,
        capacity_config: RuntimeCapacityConfig,
    ) -> Result<Self> {
        let capacity =
            RuntimeCapacityAuthority::new(capacity_config).map_err(AdapterError::Rejected)?;
        Self::new_with_authority(client, config, authority, capacity)
    }

    pub fn new_with_authority(
        client: Client,
        config: AgentSandboxConfig,
        authority: &str,
        runtime_capacity: std::sync::Arc<RuntimeCapacityAuthority>,
    ) -> Result<Self> {
        config.validate()?;
        let resource = ApiResource::from_gvk_with_plural(
            &GroupVersionKind::gvk("agents.x-k8s.io", "v1beta1", "Sandbox"),
            "sandboxes",
        );
        let scope = HomeVolumeScope::from_authority(
            "agent-sandbox-v1beta1",
            &[authority, &config.namespace, &config.deployment],
        )?;
        let native_home_scope = HomeVolumeScope::from_authority(
            "native-vct-empty-v1",
            &[authority, &config.namespace, &config.deployment],
        )?;
        Ok(Self {
            client: client.clone(),
            resume_attachments: config
                .native_resume_placement_enabled
                .then(|| resume_placement::AttachmentReader::new(client.clone())),
            pools: std::sync::Arc::new(
                AgentSandboxPools::new(client.clone(), config.clone())
                    .with_create_scope(scope.clone()),
            ),
            sandboxes: Api::namespaced_with(client.clone(), &config.namespace, &resource),
            pods: Api::namespaced(client.clone(), &config.namespace),
            claims: Api::namespaced(client, &config.namespace),
            legacy_home_scope: HomeVolumeScope::from_authority(
                "kubernetes-pvc-v1",
                &[authority, &config.namespace, &config.deployment],
            )?,
            native_home_scope,
            staging_startup_failure: None,
            suspend_handoff: std::sync::Arc::default(),
            scope,
            config,
            #[cfg(test)]
            stream_teardown_barrier: std::sync::Arc::new(std::sync::Mutex::new(None)),
            runtime_capacity,
        })
    }

    pub(crate) fn runtime_capacity(&self) -> std::sync::Arc<RuntimeCapacityAuthority> {
        self.runtime_capacity.clone()
    }

    pub fn warm_pools(&self) -> &AgentSandboxPools {
        &self.pools
    }

    pub fn with_warm_pool_v2_reflector(
        mut self,
        reflector: std::sync::Arc<PoolReflectorCache>,
    ) -> Self {
        std::sync::Arc::make_mut(&mut self.pools).set_reflector_cache(reflector);
        self
    }

    pub fn with_zero_list_mode(mut self, enabled: bool) -> Self {
        std::sync::Arc::make_mut(&mut self.pools).set_zero_list_mode(enabled);
        self
    }

    pub fn zero_list_enabled(&self) -> bool {
        self.pools.zero_list_enabled()
    }

    pub fn has_reflector(&self) -> bool {
        self.pools.has_reflector()
    }

    fn selector(&self) -> String {
        format!("{OWNER_LABEL}={}", self.config.deployment)
    }

    fn owned(&self, object: &DynamicObject) -> Result<()> {
        if object.namespace().as_deref() != Some(&self.config.namespace)
            || object.labels().get(OWNER_LABEL) != Some(&self.config.deployment)
            || object.uid().as_deref().is_none_or(str::is_empty)
            || object
                .resource_version()
                .as_deref()
                .is_none_or(str::is_empty)
        {
            return Err(rejected("Sandbox is not owned by this CMA deployment"));
        }
        Ok(())
    }

    pub async fn get(&self, runtime: &RuntimeHandle) -> Result<Option<DynamicObject>> {
        let (name, uid) = parse_handle(runtime)?;
        let Some(object) = self.sandboxes.get_opt(name).await.map_err(api_error)? else {
            return Ok(None);
        };
        self.owned(&object)?;
        if object.uid().as_deref() != Some(uid) {
            crate::hosted::NativeHttpObservation::record_origin(
                crate::owner_protocol::ReceiverSettlementFailure::AuthorityLost,
            );
            return Err(rejected("Sandbox name now belongs to a different UID"));
        }
        Ok(Some(object))
    }

    async fn resolve_actual(
        &self,
        runtime: &RuntimeHandle,
        prefetched: Option<DynamicObject>,
        absent: &str,
    ) -> Result<DynamicObject> {
        let (_, uid) = parse_handle(runtime)?;
        if let Some(object) = prefetched.filter(|object| object.uid().as_deref() == Some(uid)) {
            self.owned(&object)?;
            return Ok(object);
        }
        self.get(runtime).await?.ok_or_else(|| unavailable(absent))
    }

    fn suspended_initial(
        &self,
        uid: &str,
        prefetched: Option<DynamicObject>,
    ) -> Option<DynamicObject> {
        prefetched.filter(|object| {
            object.uid().as_deref() == Some(uid)
                && object
                    .data
                    .pointer("/spec/operatingMode")
                    .and_then(|value| value.as_str())
                    == Some("Suspended")
                && self.owned(object).is_ok()
        })
    }

    pub async fn inventory(&self) -> Result<Vec<DynamicObject>> {
        if self.zero_list_enabled() {
            return Err(unavailable(
                "Sandbox fleet LIST is disabled under Warm Pool v2 zero-LIST mode",
            ));
        }
        let mut parameters = ListParams::default().labels(&self.selector()).limit(200);
        let mut result = Vec::new();
        let mut cursors = BTreeSet::new();
        loop {
            let page = self.sandboxes.list(&parameters).await.map_err(api_error)?;
            for object in page.items {
                // Also verify ownership locally: a misconfigured/faulty endpoint
                // returning foreign resources cannot make them cleanup candidates.
                if object.labels().get(OWNER_LABEL) != Some(&self.config.deployment) {
                    continue;
                }
                self.owned(&object)?;
                result.push(object);
                if result.len() > 10_000 {
                    return Err(unavailable("CMA inventory exceeds its bound"));
                }
            }
            let Some(cursor) = page.metadata.continue_.filter(|s| !s.is_empty()) else {
                return Ok(result);
            };
            if !cursors.insert(cursor.clone()) {
                return Err(unavailable("Sandbox inventory did not advance"));
            }
            parameters = parameters.continue_token(&cursor);
        }
    }

    pub async fn pod_binding(&self, runtime: &RuntimeHandle) -> Result<PodBinding> {
        let (object, pod) = self.ready_runtime_pod(runtime).await?;
        model::runtime_pod_binding(&object, &pod)
    }

    async fn ready_runtime_pod(&self, runtime: &RuntimeHandle) -> Result<(DynamicObject, Pod)> {
        let (name, _) = parse_handle(runtime)?;
        // The handle already supplies the Pod name (1:1 with Sandbox name).
        // Both reads remain fresh; consume Sandbox authority and readiness before any Pod result.
        let (object, pod) = tokio::join!(self.get(runtime), self.pods.get_opt(name));
        let object = object?.ok_or_else(|| unavailable("Sandbox no longer exists"))?;
        let allow_started = model::is_resumed_native_vct_running(&object);
        if object.metadata.deletion_timestamp.is_some()
            || (!allow_started && !model::ready(&object))
        {
            return Err(unavailable("Sandbox is not ready"));
        }
        let pod = if object.name_any() == name {
            pod
        } else {
            // Preserve discovery from the returned object's name even for a
            // misaddressed API response; a speculative name is not proof.
            self.pods.get_opt(&object.name_any()).await
        }
        .map_err(api_error)?;
        let pod = self.owned_pod_from_opt(&object, pod)?;
        Ok((object, pod))
    }

    fn pod_binding_from_opt(&self, object: &DynamicObject, pod: Option<Pod>) -> Result<PodBinding> {
        let allow_started = model::is_resumed_native_vct_running(object);
        if object.metadata.deletion_timestamp.is_some() || (!allow_started && !model::ready(object))
        {
            return Err(unavailable("Sandbox is not ready"));
        }
        model::runtime_pod_binding(object, &self.owned_pod_from_opt(object, pod)?)
    }

    fn owned_pod_from_opt(&self, object: &DynamicObject, pod: Option<Pod>) -> Result<Pod> {
        let name = object.name_any();
        let uid = object.uid().ok_or_else(|| rejected("Sandbox has no UID"))?;
        match pod {
            Some(pod) if model::owned_pod(&pod, &self.config, &name, &uid) => Ok(pod),
            _ => Err(unavailable("Sandbox has no owned Pod")),
        }
    }

    pub(crate) fn control_token(&self, runtime_name: &str) -> String {
        use ring::hmac;
        let key = hmac::Key::new(hmac::HMAC_SHA256, self.config.control_key.as_bytes());
        let message = format!(
            "cma-agent-sandbox-control-v1\0{}\0{}\0{runtime_name}",
            self.config.namespace, self.config.deployment
        );
        hmac::sign(&key, message.as_bytes())
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}
fn unavailable(detail: &str) -> AdapterError {
    AdapterError::Unavailable(detail.into())
}
fn api_error(error: kube::Error) -> AdapterError {
    observe_receiver_dependency(&error);
    match error {
        kube::Error::Api(response) if response.code == 409 && response.reason == "Conflict" => {
            // Let the durable worker re-read and verify the same UID-bound resources.
            unavailable("Kubernetes Sandbox resource changed; retry after revalidation")
        }
        kube::Error::Api(response) if response.code == 429 => {
            AdapterError::AtCapacity("Kubernetes API throttled the request".into())
        }
        kube::Error::Api(response) if matches!(response.code, 400 | 401 | 403 | 409 | 422) => {
            rejected(&format!(
                "Kubernetes rejected Sandbox operation ({})",
                response.code
            ))
        }
        _ => unavailable("Kubernetes Sandbox operation failed"),
    }
}

fn observe_receiver_dependency(error: &kube::Error) {
    crate::hosted::NativeHttpObservation::record_origin(
        crate::owner_protocol::settlement::kube_failure(error),
    );
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod http_tests;
