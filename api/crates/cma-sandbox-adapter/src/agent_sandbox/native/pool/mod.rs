//! Native extension resources; pool members carry no tenant configuration.
use crate::{
    management_observation::{create_pool_definition, ensure_pool_definition, PoolObservationError},
    management_seed::{verify_pool_seed, PoolSeedError},
    pool_association as association,
};
mod claim_guard;
#[cfg(test)]
mod claim_guard_tests;
#[path = "claims_caller.rs"]
mod claims;
#[path = "cleanup_caller.rs"]
mod cleanup;
#[path = "cleanup_inventory_caller.rs"]
pub(super) mod cleanup_inventory;
#[path = "cleanup_pod_metadata_caller.rs"]
mod cleanup_pod_metadata;
mod control;
#[path = "create_rollback_caller.rs"]
mod create_rollback;
mod discovery;
#[path = "home_caller.rs"]
mod home;
mod home_origin;
#[path = "native_home_caller.rs"]
mod native_home;
#[path = "native_home_recovery_caller.rs"]
mod native_home_recovery;
#[path = "native_home_snapshots_caller.rs"]
mod native_home_snapshots;
#[path = "native_home_store_caller.rs"]
mod native_home_store;
#[path = "native_proof_caller.rs"]
mod native_proof;
pub use native_home_snapshots::{
    NativeHomeSnapshotObservation, NativeHomeSnapshotRequest, NativeHomeSnapshotSource,
};
pub use native_home_store::NativeHomeVolumes;
pub(crate) use native_proof::NativeHomeRevision;
mod binding_resources;
mod management;
mod model;
mod reflector_cache;
mod reflector_watch;
mod static_netpol;
pub use crate::native_pool_pod_policy::NativeFsGroupChangePolicy;
#[path = "reconciliation_caller.rs"]
mod reconciliation;
#[path = "recovery_caller.rs"]
mod recovery;
#[path = "runtime_caller.rs"]
mod runtime;
pub(super) use runtime::is_resumed_native_vct_generation;
#[path = "runtime_upgrade_caller.rs"]
pub(crate) mod runtime_upgrade;
#[path = "sandbox_census_caller.rs"]
mod sandbox_census;
#[path = "v2_claim_caller.rs"]
mod v2_claim;
#[path = "v2_cleanup_caller.rs"]
mod v2_cleanup;
#[path = "v2_control_caller.rs"]
mod v2_control;
#[path = "v2_mock_caller.rs"]
mod v2_mock;
use crate::v2_trace;

use kube::{
    api::DynamicObject,
    core::{ApiResource, GroupVersionKind},
    Api, Client, ResourceExt,
};

use super::{api_error, rejected, unavailable, AgentSandboxConfig, OWNER_LABEL};
use cma_runtime_wire::home_volume::HomeVolumePolicy;
use cma_sandbox_contract::error::Result;

pub use cleanup::{NativePoolCleanup, NativePoolMember};
pub use control::NativePoolControl;
pub use home_origin::{v2_claim_name, NativePoolHomeOrigin};
pub use management::NativePoolConfiguration;
pub use model::{
    NativePoolBinding, NativePoolClaim, NativePoolClaimRequest, NativePoolPodPolicy,
    NativePoolSpec, NativePoolSpecValidation, NativePoolStatus,
};
pub use reflector_cache::{
    CachedPoolView, CachedStaticNetPol, PoolProjection, PoolReflectorCache, PoolReflectorHandle,
    ReflectorHealth,
};
pub use static_netpol::{
    isolation_profile_sha256, static_network_policy_name, unrestricted_isolation_profile_sha256,
    StaticNetworkPolicyReceipt, STATIC_NETPOL_DIGEST_ANNOTATION, STATIC_NETPOL_LABEL,
};
pub use v2_claim::{
    AbortedClaimAbsence, AbortedClaimCheckpoint, DetachedHomeAuthority, V2ClaimFence,
    V2ClaimRequest,
};
pub use v2_control::{
    NativePoolControlV2, PoolFenceMetadata, PoolReconcileSpec, PoolRemovalStatus,
};
pub use v2_mock::{MockNativePoolControlV2, MockWarmPoolAdapter, MockWarmPoolFault};
pub use v2_trace::{PoolReconcileTrace, PoolWriteDecision, ProviderWrite};
pub(crate) use crate::NATIVE_HOME_ANNOTATION;
pub(crate) use crate::home_native_recovery::NATIVE_HOME_REQUEST_LABEL;
pub(super) use model::contains as contains_spec;
pub(super) use runtime::RUNTIME_REQUEST_ANNOTATION;

use crate::management_definition::DEFINITION_ANNOTATION;
#[cfg(test)]
use crate::management_definition::DIGEST_ANNOTATION;
pub(super) use crate::NATIVE_POOL_API_VERSION as API_VERSION;
const API_GROUP: &str = "extensions.agents.x-k8s.io";
const POOL_RESOURCE: &str = "sandboxwarmpools";
const TEMPLATE_RESOURCE: &str = "sandboxtemplates";

/// Register the pool reflector restart and legacy inventory series at zero.
pub fn initialize_metrics() {
    reflector_cache::initialize_restart_metrics();
    management::initialize_inventory_metric();
}

#[derive(Clone)]
pub struct AgentSandboxPools {
    create_scope: Option<cma_runtime_wire::home_volume::HomeVolumeScope>,
    reflector: Option<std::sync::Arc<PoolReflectorCache>>,
    static_network_policy_mode: bool,
    zero_list_mode: bool,
    templates: Api<DynamicObject>,
    pools: Api<DynamicObject>,
    claims: Api<DynamicObject>,
    seeds: Api<DynamicObject>,
    native_snapshots: Api<DynamicObject>,
    native_snapshot_contents: Api<DynamicObject>,
    members: Api<DynamicObject>,
    pods: Api<DynamicObject>,
    volumes: Api<k8s_openapi::api::core::v1::PersistentVolumeClaim>,
    network_policies: Api<k8s_openapi::api::networking::v1::NetworkPolicy>,
    config: AgentSandboxConfig,
}

impl AgentSandboxPools {
    pub(crate) async fn metric_controller(&self, member: &DynamicObject) -> Result<(bool, String)> {
        use crate::metric_controller::{metric_controller, MetricControllerError};

        metric_controller(
            member,
            &self.config.namespace,
            &self.config.deployment,
            &self.pools,
            &self.claims,
        )
        .await
        .map_err(|error| match error {
            MetricControllerError::OwnerAbsent => rejected("metric member controller absent"),
            MetricControllerError::Unsupported => rejected("unsupported metric controller"),
            MetricControllerError::IdentityChanged => {
                rejected("metric controller UID or deployment changed")
            }
            MetricControllerError::Lookup(error) => api_error(error),
        })
    }

    pub(super) fn new(client: Client, config: AgentSandboxConfig) -> Self {
        let extensions = |kind, plural| {
            resource(
                client.clone(),
                &config.namespace,
                API_GROUP,
                "v1beta1",
                kind,
                plural,
            )
        };
        Self {
            create_scope: None,
            reflector: None,
            static_network_policy_mode: false,
            zero_list_mode: false,
            templates: extensions("SandboxTemplate", TEMPLATE_RESOURCE),
            pools: extensions("SandboxWarmPool", POOL_RESOURCE),
            claims: extensions("SandboxClaim", "sandboxclaims"),
            seeds: resource(
                client.clone(),
                &config.namespace,
                "snapshot.storage.k8s.io",
                "v1",
                "VolumeSnapshot",
                "volumesnapshots",
            ),
            native_snapshots: resource(
                client.clone(),
                &config.namespace,
                "snapshot.storage.k8s.io",
                "v1",
                "VolumeSnapshot",
                "volumesnapshots",
            ),
            native_snapshot_contents: cluster_resource(
                client.clone(),
                "snapshot.storage.k8s.io",
                "v1",
                "VolumeSnapshotContent",
                "volumesnapshotcontents",
            ),
            members: resource(
                client.clone(),
                &config.namespace,
                "agents.x-k8s.io",
                "v1beta1",
                "Sandbox",
                "sandboxes",
            ),
            pods: resource(client.clone(), &config.namespace, "", "v1", "Pod", "pods"),
            volumes: Api::namespaced(client.clone(), &config.namespace),
            network_policies: Api::namespaced(client, &config.namespace),
            config,
        }
    }

    // formal: no decision — Store the supplied create scope in the optional field.
    pub(super) fn with_create_scope(mut self, scope: cma_runtime_wire::home_volume::HomeVolumeScope) -> Self {
        self.create_scope = Some(scope);
        self
    }

    /// Attach a Watch-backed `PoolReflectorCache` and enable Warm Pool v2 static
    /// `NetworkPolicy` verification (0-HTTP hot path, 0 `SandboxTemplate` reads on `Op 7 Revive`).
    pub fn with_reflector_cache(mut self, reflector: std::sync::Arc<PoolReflectorCache>) -> Self {
        self.reflector = Some(reflector);
        self.static_network_policy_mode = true;
        self.zero_list_mode = true;
        self
    }

    pub(crate) fn set_reflector_cache(&mut self, reflector: std::sync::Arc<PoolReflectorCache>) {
        self.reflector = Some(reflector);
        self.static_network_policy_mode = true;
        self.zero_list_mode = true;
    }

    /// Enable or disable Warm Pool v2 zero-LIST mode explicitly.
    // formal: no decision — Store the supplied zero-LIST flag.
    pub fn with_zero_list_mode(mut self, enabled: bool) -> Self {
        self.zero_list_mode = enabled;
        self
    }

    // formal: no decision — Store the supplied zero-LIST flag.
    pub(crate) fn set_zero_list_mode(&mut self, enabled: bool) {
        self.zero_list_mode = enabled;
    }

    // formal: no decision — Return the stored zero-LIST flag.
    pub fn zero_list_enabled(&self) -> bool {
        self.zero_list_mode
    }

    /// Enable or disable Warm Pool v2 static `NetworkPolicy` mode explicitly.
    // formal: no decision — Store the supplied static NetworkPolicy flag.
    pub fn with_static_network_policy_mode(mut self, enabled: bool) -> Self {
        self.static_network_policy_mode = enabled;
        self
    }

    // formal: no decision — Return a borrow of the optional reflector handle.
    pub fn reflector(&self) -> Option<&std::sync::Arc<PoolReflectorCache>> {
        self.reflector.as_ref()
    }

    // formal: no decision — Return whether the optional reflector handle is present.
    pub fn has_reflector(&self) -> bool {
        self.reflector.is_some()
    }

    /// Reconcile one immutable pool's replica target. The caller records its target
    /// before I/O and serializes target updates; replicas are not part of pool identity.
    pub async fn configure(
        &self,
        spec: &NativePoolSpec,
        replicas: u32,
    ) -> Result<NativePoolStatus> {
        if replicas > 1000 {
            return Err(rejected("native warm pool target exceeds its bound"));
        }
        management::require_canary_target(spec, replicas)?;
        let desired_template = model::template(&self.config, spec)?;
        // Scaling an existing pool down must remain possible after its seed is
        // retired. A zero-sized pool cannot create a Pod/PVC from that seed.
        if replicas != 0 {
            self.verify_seed(&spec.home).await?;
        }
        self.configure_target(spec, replicas, &desired_template)
            .await
    }

    async fn configure_target(
        &self,
        spec: &NativePoolSpec,
        replicas: u32,
        desired_template: &DynamicObject,
    ) -> Result<NativePoolStatus> {
        let template = ensure_observed(&self.templates, desired_template).await?;
        let desired = model::pool(&self.config, spec, &template, replicas)?;
        let pool = match self
            .pools
            .get_opt(&desired.name_any())
            .await
            .map_err(api_error)?
        {
            None => create_observed(&self.pools, &desired).await?,
            Some(actual) => self.apply_target(actual, &desired).await?,
        };
        model::verify(&pool, &desired)?;
        management::status(
            management::binding(&self.config, spec, &template, &pool)?,
            &pool,
        )
    }

    // formal: blocked — Verify legacy snapshot Home through Adapter after the original policy validation. | Typed Home policy, Kubernetes GET and error conversion | Native VCT bypasses the legacy seed read. Preserve the exact refusal for unavailable or changed identity. | agent_sandbox::pool::tests::legacy_pool_seed_read_preserves_identity_and_provider_refusals
    async fn verify_seed(&self, policy: &HomeVolumePolicy) -> Result<()> {
        policy.validate()?;
        if policy.is_native_vct() {
            return Ok(());
        }
        verify_pool_seed(
            &self.seeds,
            &policy.template_name,
            &policy.template_generation,
        )
        .await
        .map_err(|error| match error {
            PoolSeedError::Provider(error) => api_error(error),
            PoolSeedError::Identity => {
                rejected("native pool home seed is unavailable or changed identity")
            }
        })
    }

    pub(crate) async fn verify_explicit_template_policy(
        &self,
        binding: &NativePoolBinding,
    ) -> Result<()> {
        if self.static_network_policy_mode {
            return self.verify_static_network_policy(&binding.pod_policy).await;
        }
        if binding.pod_policy.template_network_policy.is_some()
            || binding.pod_policy.fs_group_change_policy.is_some()
        {
            self.bound_template_policy(binding).await?;
        }
        Ok(())
    }

    async fn verify_binding(&self, binding: &NativePoolBinding) -> Result<()> {
        let (_, pool) = self.bound_resources(binding).await?;
        binding_resources::admitting(&pool)?;
        self.verify_seed(&binding.spec.home).await
    }
}

fn resource(
    client: Client,
    namespace: &str,
    group: &str,
    version: &str,
    kind: &str,
    plural: &str,
) -> Api<DynamicObject> {
    Api::namespaced_with(
        client,
        namespace,
        &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(group, version, kind), plural),
    )
}

fn cluster_resource(
    client: Client,
    group: &str,
    version: &str,
    kind: &str,
    plural: &str,
) -> Api<DynamicObject> {
    Api::all_with(
        client,
        &ApiResource::from_gvk_with_plural(&GroupVersionKind::gvk(group, version, kind), plural),
    )
}

// formal: blocked — Observe or create one exact original pool definition through Adapter. | Kubernetes and the Layer 3 error mapping | Preserve verification and original provider refusal. | agent_sandbox::pool::tests::pool_prewarms_independent_seeded_disks_without_tenant_identity_and_replays_lost_writes
async fn ensure_observed(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject> {
    ensure_pool_definition(api, desired)
        .await
        .map_err(pool_observation_error)
}

// formal: blocked — Preserve verified Create readback for unjournaled original pool objects. | Kubernetes and the Layer 3 error mapping | Retain the original one POST and at most one named reread. | agent_sandbox::pool::tests::pool_prewarms_independent_seeded_disks_without_tenant_identity_and_replays_lost_writes
async fn create_observed(
    api: &Api<DynamicObject>,
    desired: &DynamicObject,
) -> Result<DynamicObject> {
    create_pool_definition(api, desired)
        .await
        .map_err(pool_observation_error)
}

// formal: blocked — Preserve Kubernetes and pool verification errors at the Layer 3 boundary. | kube::Error and PoolVerificationError | Use the original provider and verification mappings. | agent_sandbox::pool::tests::pool_refuses_unverified_images_seed_replacements_foreign_objects_and_spec_drift
fn pool_observation_error(error: PoolObservationError) -> cma_sandbox_contract::error::AdapterError {
    match error {
        PoolObservationError::Provider(error) => api_error(error),
        PoolObservationError::Verification(error) => model::pool_verification_error(error),
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fixture;

#[cfg(test)]
mod fixture_exec;

#[cfg(test)]
mod fixture_watch;

#[cfg(test)]
mod static_netpol_tests;

#[cfg(test)]
mod reflector_cache_tests;

#[cfg(test)]
mod retirement_witness_tests;

#[cfg(test)]
mod v2_claim_tests;

#[cfg(test)]
mod watch_read_tests;

#[cfg(test)]
mod home_tests;

#[cfg(test)]
mod recovery_tests;

#[cfg(test)]
mod runtime_tests;

#[cfg(test)]
mod backend_tests;

#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
mod management_tests;

#[cfg(test)]
mod native_home_tests;

#[cfg(test)]
mod network_policy_tests;

#[cfg(test)]
mod fs_group_policy_tests;

#[cfg(test)]
mod native_admission_read_tests;
#[cfg(test)]
mod native_startup_read_tests;
#[cfg(test)]
mod policy_read_tests;
#[cfg(test)]
mod read_fixture;
#[cfg(test)]
mod selection_read_tests;

#[cfg(test)]
mod inventory_resilience_tests;

#[path = "claim_inventory_caller.rs"]
mod claim_inventory;
#[path = "home_inventory_caller.rs"]
mod home_inventory;

#[cfg(test)]
mod home_inventory_tests;

#[cfg(test)]
mod cleanup_inventory_tests;

#[cfg(test)]
pub(super) use model::claim as create_rollback_test_claim;
#[cfg(test)]
pub(super) use tests::spec as create_rollback_test_pool_spec;
