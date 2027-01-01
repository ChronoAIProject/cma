//! Direct, ownership-confined integration with the infra-owned agent-sandbox API.
//! The controller creates Pods; CMA submits and observes only its own resources.

mod allocation_dispatch;
pub(crate) use allocation_dispatch::single_create_request;
mod allocation_rollback;
mod assignment;
pub(crate) mod connection;
mod create_outcome {
    use super::connection::MetadataPreDispatchError;
    use crate::{CreateDisposition, CreatePolicy};

    // formal: core — Classify the same provider result with this transport's pre-dispatch error identity. | cma_sandbox_adapter::create_outcome::outcome
    pub(super) fn outcome<T>(policy: CreatePolicy, result: &kube::Result<T>) -> CreateDisposition {
        crate::create_outcome::outcome::<T, MetadataPreDispatchError>(policy, result)
    }

    #[cfg(test)]
    #[path = "tests.rs"]
    mod tests;
}
pub(crate) mod funding;
mod idle_bootstrap;
mod lifecycle;
mod metric_candidates;
mod metric_observation;
pub use crate::metric_candidates::{MetricCandidate, MetricCandidates};
mod model;
use crate::adapter_error::{api_error, observe_receiver_dependency};
pub use crate::metric_observation::{MetricIdentity, MetricRuntime};
use crate::capacity;
use crate::claim_inventory_policy::{
    claim_inventory_label, claim_inventory_list_allowed, inventory_continuation,
};
use crate::lifecycle_policy::{
    lifecycle_member_exists, sandbox_client_authority, sandbox_owned_metadata,
    sandbox_inventory_count_allowed, sandbox_ready_for_binding, sandbox_suspended_prefetch,
};
mod claim_guard;
mod discovery;
mod native_assignment;
pub(crate) use capacity::RuntimePermit;
pub use capacity::RuntimePermitKind;
pub use crate::capacity_model::RuntimeWorkloadScope;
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
    crate::readiness_observation::NativeReadinessObservation,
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
mod native_runtime_proof;
#[path = "receiver_incarnation_caller.rs"]
mod receiver_incarnation;
pub(crate) use native_runtime_proof::NativeRuntimeProof;
pub(crate) use pool::NativeHomeRevision;
mod nonexecuting;
use crate::observation;
#[cfg(test)]
use crate::pods;
mod pool;
#[path = "pool_runtime_caller.rs"]
mod pool_runtime;
pub(crate) use crate::provision_timing;
#[path = "resume_placement_caller.rs"]
mod resume_placement;
pub(crate) use crate::resume_timing;
#[path = "runtime_recovery_caller.rs"]
mod runtime_recovery;
#[path = "runtime_stream_caller.rs"]
mod runtime_stream;
#[path = "startup_termination_caller.rs"]
mod startup_termination;
#[path = "suspension_caller.rs"]
mod suspension;
use crate::target_startup;
pub(crate) use startup_termination::{startup_boot_identity, startup_incarnation};
pub(crate) use target_startup::TargetStartupExpectation;
#[path = "upgrade_caller.rs"]
mod upgrade;
#[path = "watch_ready_caller.rs"]
mod watch_ready;
pub use cma_sandbox_contract::runtime_startup_policy::{
    RetainedStartupPolicyPredecessor, RetainedStartupPolicyUpgrade,
};

use cma_runtime_wire::{home_volume::HomeVolumeScope, runtime::RuntimeHandle};

type RuntimeTransitionPermit = cma_sandbox_contract::runtime::RuntimeTransitionPermit<RuntimeHandle>;
use cma_sandbox_contract::error::{AdapterError, Result};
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
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use runtime_stream::TeardownControl;
#[path = "relay_readiness_retry_caller.rs"]
pub(crate) mod relay_readiness_retry;
pub(crate) use runtime_stream::RuntimeStreamKind;
pub(crate) use crate::OWNER_LABEL;
const RUNTIME_LABEL: &str = "cma/runtime-name";
use crate::sandbox_model::SPEC_ANNOTATION;

pub(crate) enum WaitReadyOutcome {
    Ready((DynamicObject, Pod, PodBinding)),
    TargetStartupExited(cma_sandbox_contract::error::RuntimeTargetStartupExit),
    WaitingBlocked {
        reason: &'static str,
        boot: Option<String>,
        termination: Option<crate::startup_termination::StartupTermination>,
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
    staging_startup_failure: Option<cma_runtime_wire::runtime_bootstrap::StagingStartupFailure>,
    suspend_handoff: std::sync::Arc<suspension::SuspendHandoff>,
    pub(crate) runtime_capacity: std::sync::Arc<RuntimeCapacityAuthority>,
    _stream_teardown_barrier: runtime_stream::TeardownBarrierSlot,
}

impl AgentSandboxClient {
    // formal: no decision — Store the supplied startup fixture value directly.
    pub fn with_staging_startup_failure(
        mut self,
        fault: Option<cma_runtime_wire::runtime_bootstrap::StagingStartupFailure>,
    ) -> Self {
        self.staging_startup_failure = fault;
        self
    }

    // formal: core — Apply the original two Arc identities, full configuration, native Home scope and startup fault. | agent_sandbox::lifecycle_policy::sandbox_client_authority
    pub(crate) fn shares_runtime_authority(&self, other: &Self) -> bool {
        sandbox_client_authority(
            std::sync::Arc::ptr_eq(&self.pools, &other.pools),
            std::sync::Arc::ptr_eq(&self.runtime_capacity, &other.runtime_capacity),
            self.config == other.config,
            self.native_home_scope == other.native_home_scope,
            self.staging_startup_failure == other.staging_startup_failure,
        )
    }

    // formal: blocked — Obtain the original inferred Kubernetes client and pass the same authority and supplied configuration to the constructor. | Kube discovery | Explicit connection failures retain their original category through the native connection facade. | agent_sandbox::native::connection::tests::explicit_native_connection_does_not_infer_on_failure
    pub async fn infer(config: AgentSandboxConfig) -> Result<Self> {
        let connection = resolve_kubernetes_connection(None).await?;
        Self::new(connection.client, config, &connection.authority)
    }

    // formal: no decision — Forward the client, configuration and authority with the same default capacity.
    pub fn new(client: Client, config: AgentSandboxConfig, authority: &str) -> Result<Self> {
        Self::new_with_capacity(client, config, authority, RuntimeCapacityConfig::default())
    }

    // formal: blocked — Build capacity from the original configuration before constructing the native client. | Runtime capacity and Kube client construction | Capacity refusal keeps its original detail and precedes deployment validation. | agent_sandbox::native::tests::native_client_construction_preserves_capacity_refusal_and_scope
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

    // formal: blocked — Construct the original namespace-bound APIs and scopes after validating the deployment. | kube Client, retained scopes and Arc | Retain the supplied capacity and only construct an attachment reader for the original enable flag. | agent_sandbox::native::tests::native_client_construction_preserves_capacity_refusal_and_scope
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
            _stream_teardown_barrier: Default::default(),
            runtime_capacity,
        })
    }

    // formal: no decision — Clone the original capacity authority handle.
    pub(crate) fn runtime_capacity(&self) -> std::sync::Arc<RuntimeCapacityAuthority> {
        self.runtime_capacity.clone()
    }

    // formal: no decision — Return the current shared pool handle.
    pub fn warm_pools(&self) -> &AgentSandboxPools {
        &self.pools
    }

    // formal: no decision — Set the supplied reflector on the current pool through Arc copy-on-write.
    pub fn with_warm_pool_v2_reflector(
        mut self,
        reflector: std::sync::Arc<PoolReflectorCache>,
    ) -> Self {
        std::sync::Arc::make_mut(&mut self.pools).set_reflector_cache(reflector);
        self
    }

    // formal: no decision — Set the supplied zero-LIST mode on the current pool through Arc copy-on-write.
    pub fn with_zero_list_mode(mut self, enabled: bool) -> Self {
        std::sync::Arc::make_mut(&mut self.pools).set_zero_list_mode(enabled);
        self
    }

    // formal: no decision — Read the same zero-LIST flag from the pool handle.
    pub fn zero_list_enabled(&self) -> bool {
        self.pools.zero_list_enabled()
    }

    // formal: no decision — Read whether the same pool handle holds a reflector.
    pub fn has_reflector(&self) -> bool {
        self.pools.has_reflector()
    }

    // formal: no decision — Format the existing deployment label selector.
    fn selector(&self) -> String {
        format!("{OWNER_LABEL}={}", self.config.deployment)
    }

    // formal: core — Check the provider namespace, original deployment label, UID and resource version. | agent_sandbox::lifecycle_policy::sandbox_owned_metadata
    fn owned(&self, object: &DynamicObject) -> Result<()> {
        if !sandbox_owned_metadata(
            object.metadata.namespace.as_deref(),
            &self.config.namespace,
            object.labels().get(OWNER_LABEL).map(String::as_str),
            &self.config.deployment,
            object.metadata.uid.as_deref(),
            object.metadata.resource_version.as_deref(),
        ) {
            return Err(rejected("Sandbox is not owned by this CMA deployment"));
        }
        Ok(())
    }

    // formal: blocked — Read the original named Sandbox and require current ownership before matching the requested UID. | Kubernetes named GET and authority observation | Distinguish absent, ownership refusal and a replacement with the same name. | agent_sandbox::native::http_tests::pod_read_tests::pod_binding_consumes_sandbox_authority_before_faster_pod_failure
    pub async fn get(&self, runtime: &RuntimeHandle) -> Result<Option<DynamicObject>> {
        let (name, uid) = parse_handle(runtime)?;
        let Some(object) = self.sandboxes.get_opt(name).await.map_err(api_error)? else {
            return Ok(None);
        };
        self.owned(&object)?;
        if !lifecycle_member_exists(object.metadata.uid.as_deref(), uid) {
            crate::native_http_observation::NativeHttpObservation::record_origin(
                cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure::AuthorityLost,
            );
            return Err(rejected("Sandbox name now belongs to a different UID"));
        }
        Ok(Some(object))
    }

    // formal: blocked — Reuse only a prefetched Sandbox with the original UID and current ownership. | Kubernetes named GET fallback | A same-UID ownership refusal remains final and a different UID triggers one fresh read. | agent_sandbox::native::tests::native_prefetch_rechecks_uid_and_refuses_foreign_ownership
    async fn resolve_actual(
        &self,
        runtime: &RuntimeHandle,
        prefetched: Option<DynamicObject>,
        absent: &str,
    ) -> Result<DynamicObject> {
        let (_, uid) = parse_handle(runtime)?;
        if let Some(object) = prefetched.filter(|object| lifecycle_member_exists(object.metadata.uid.as_deref(), uid)) {
            self.owned(&object)?;
            return Ok(object);
        }
        self.get(runtime).await?.ok_or_else(|| unavailable(absent))
    }

    // formal: core — Decide whether the original prefetched Sandbox is usable for suspension observation. | agent_sandbox::lifecycle_policy::sandbox_suspended_prefetch
    fn suspended_initial(
        &self,
        uid: &str,
        prefetched: Option<DynamicObject>,
    ) -> Option<DynamicObject> {
        prefetched.filter(|object| {
            sandbox_suspended_prefetch(
                object.metadata.uid.as_deref(),
                uid,
                object.data.pointer("/spec/operatingMode").and_then(|value| value.as_str()),
                self.owned(object).is_ok(),
            )
        })
    }

    // formal: blocked — Run the original bounded Kubernetes Sandbox inventory and advance using the actual provider continuation. | Kube LIST and cursor set | Skip foreign labels, refuse malformed owned rows and repeated cursors, and retain the original zero-LIST refusal and count limit. | agent_sandbox::native::tests::native_inventory_preserves_cursor_and_owned_row_refusals
    pub async fn inventory(&self) -> Result<Vec<DynamicObject>> {
        if !claim_inventory_list_allowed(self.zero_list_enabled()) {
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
                if !claim_inventory_label(
                    object.labels().get(OWNER_LABEL).map(String::as_str),
                    &self.config.deployment,
                ) {
                    continue;
                }
                self.owned(&object)?;
                result.push(object);
                if !sandbox_inventory_count_allowed(result.len()) {
                    return Err(unavailable("CMA inventory exceeds its bound"));
                }
            }
            let Some(cursor) = inventory_continuation(page.metadata.continue_.as_deref()) else {
                return Ok(result);
            };
            if !cursors.insert(cursor.to_owned()) {
                return Err(unavailable("Sandbox inventory did not advance"));
            }
            parameters = parameters.continue_token(cursor);
        }
    }

    // formal: no decision — Pass the original ready member and its owned Pod to the binding model.
    pub async fn pod_binding(&self, runtime: &RuntimeHandle) -> Result<PodBinding> {
        let (object, pod) = self.ready_runtime_pod(runtime).await?;
        model::runtime_pod_binding(&object, &pod)
    }

    // formal: blocked — Consume the original Sandbox result before the speculative Pod read and preserve any named fallback. | Concurrent Kubernetes named GET and Pod ownership | Refuse a terminating or unready Sandbox through sandbox_ready_for_binding before consuming a Pod result. | agent_sandbox::native::http_tests::pod_read_tests::pod_binding_retains_returned_name_discovery_for_a_misaddressed_response
    async fn ready_runtime_pod(&self, runtime: &RuntimeHandle) -> Result<(DynamicObject, Pod)> {
        let (name, _) = parse_handle(runtime)?;
        // The handle already supplies the Pod name (1:1 with Sandbox name).
        // Both reads remain fresh; consume Sandbox authority and readiness before any Pod result.
        let (object, pod) = tokio::join!(self.get(runtime), self.pods.get_opt(name));
        let object = object?.ok_or_else(|| unavailable("Sandbox no longer exists"))?;
        let allow_started = model::is_resumed_native_vct_running(&object);
        let deleting = object.metadata.deletion_timestamp.is_some();
        let ready = (!deleting && !allow_started).then(|| model::ready(&object));
        if !sandbox_ready_for_binding(deleting, allow_started, ready) {
            return Err(unavailable("Sandbox is not ready"));
        }
        let pod = if crate::assignment_policy::assignment_candidate_name_matches(&object.name_any(), name) {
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

    // formal: blocked — Consume original Sandbox readiness and Pod ownership before computing a binding. | Kubernetes ResourceExt and optional Pod observation | Use the same readiness rule and retain the no-owned-Pod refusal. | agent_sandbox::native::tests::native_binding_checks_readiness_before_the_pod
    fn pod_binding_from_opt(&self, object: &DynamicObject, pod: Option<Pod>) -> Result<PodBinding> {
        let allow_started = model::is_resumed_native_vct_running(object);
        let deleting = object.metadata.deletion_timestamp.is_some();
        let ready = (!deleting && !allow_started).then(|| model::ready(object));
        if !sandbox_ready_for_binding(deleting, allow_started, ready) {
            return Err(unavailable("Sandbox is not ready"));
        }
        model::runtime_pod_binding(object, &self.owned_pod_from_opt(object, pod)?)
    }

    // formal: blocked — Bind the observed optional Pod to the exact current Sandbox owner. | Kubernetes ResourceExt and Pod owner references | Preserve missing Sandbox UID before checking the Pod, including absence and ownership refusal. | agent_sandbox::native::tests::native_binding_checks_readiness_before_the_pod
    fn owned_pod_from_opt(&self, object: &DynamicObject, pod: Option<Pod>) -> Result<Pod> {
        let name = object.name_any();
        let uid = object.uid().ok_or_else(|| rejected("Sandbox has no UID"))?;
        match pod {
            Some(pod) if model::owned_pod(&pod, &self.config, &name, &uid) => Ok(pod),
            _ => Err(unavailable("Sandbox has no owned Pod")),
        }
    }

    // formal: blocked — Sign the original namespace, deployment and runtime name framing. | ring HMAC and hexadecimal formatting | Preserve the original framing and token contract. | agent_sandbox::native::http_tests::lost_create_response_recovers_same_uid_and_changed_spec_is_refused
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

// formal: no decision — Wrap the supplied detail in the original rejection variant.
fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

// formal: no decision — Wrap the supplied detail in the original unavailable variant.
fn unavailable(detail: &str) -> AdapterError {
    AdapterError::Unavailable(detail.into())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod http_tests;
