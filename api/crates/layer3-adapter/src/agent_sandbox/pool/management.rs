//! Discover and resize original pools without replacing their admission policy.
use cma_sandbox_adapter::{
    claim_inventory_policy::InventoryPageError,
    management_definition::encode_pool_definition,
    management_inventory::{list_pool_inventory, PoolInventoryError},
    management_inventory_policy::{pool_inventory_source, PoolInventorySource},
    management_observation::verify_pool_spec_pair,
    management_plan_policy::{
        pool_cold_authority_matches, pool_plan_authority_matches, pool_plan_scope_matches,
    },
    management_selection::{
        pool_missing_cold_can_create, pool_selection_canary_allowed, pool_selection_image_matches,
        pool_selection_legacy_matches, pool_selection_matches, pool_selection_request_matches,
    },
    management_status::{native_pool_ready, native_pool_target},
    management_status_policy::{native_pool_canary_target_allowed, native_pool_target_value},
    management_target::{apply_pool_target, PoolTargetError},
    management_target_policy::{pool_resize_checks_seed, BoundPoolSpecError},
};
use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};

use super::{
    api_error, model, rejected, unavailable, AgentSandboxConfig, AgentSandboxPools,
    NativePoolBinding, NativePoolPodPolicy, NativePoolSpec, NativePoolStatus, Result,
};

pub(super) use cma_sandbox_adapter::management_inventory::INVENTORY_DISCOVERY_CONCURRENCY;
/// Entries into the legacy inventory, counted before its cache or listing path.
const LEGACY_INVENTORY_CALLS: &str = "cma_warm_pool_legacy_inventory_calls_total";

/// Register the legacy inventory entry count at zero.
pub(super) fn initialize_inventory_metric() {
    metrics::counter!(LEGACY_INVENTORY_CALLS).increment(0);
}

/// Persist before the initial configure call, including deployment Pod defaults.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolConfiguration {
    pub spec: NativePoolSpec,
    pub pod_policy: NativePoolPodPolicy,
    pub namespace: String,
    pub deployment: String,
    pub config_sha256: String,
}

// formal: blocked — Encode the original pool definition through Adapter. | Serde JSON | Preserve configured Pod policy and the existing error. | agent_sandbox::pool::management_tests::inventory_reconstructs_exact_bindings_and_selection_requires_current_ready_policy
pub(super) fn definition(config: &AgentSandboxConfig, spec: &NativePoolSpec) -> Result<String> {
    encode_pool_definition(spec, NativePoolPodPolicy::from(config))
        .map_err(|_| rejected("native pool definition is invalid"))
}

impl AgentSandboxPools {
    pub fn plan(&self, spec: &NativePoolSpec) -> Result<NativePoolConfiguration> {
        Ok(NativePoolConfiguration {
            spec: spec.clone(),
            pod_policy: NativePoolPodPolicy::from(&self.config),
            namespace: self.config.namespace.clone(),
            deployment: self.config.deployment.clone(),
            config_sha256: model::digest(&self.config, spec)?,
        })
    }

    // formal: blocked — Rebuild the retained plan and configure only under the original authority. | Typed Pod policy reconstruction, validation and provider effects | Check namespace and deployment first. Validate the complete rebuilt plan before any provider call. | agent_sandbox::pool::management_tests::planned_configuration_refuses_foreign_scope_before_rebuilding
    pub async fn configure_planned(
        &self,
        plan: &NativePoolConfiguration,
        replicas: u32,
    ) -> Result<NativePoolStatus> {
        let mut original = self.clone();
        original.config.runtime_class = plan.pod_policy.runtime_class.clone();
        original.config.service_account = plan.pod_policy.service_account.clone();
        original.config.image_pull_secrets = plan.pod_policy.image_pull_secrets.clone();
        original.config.template_network_policy = plan.pod_policy.template_network_policy.clone();
        original.config.template_fs_group_change_policy = plan.pod_policy.fs_group_change_policy;
        let scope_matches = pool_plan_scope_matches(
            (&plan.namespace, &plan.deployment),
            (&self.config.namespace, &self.config.deployment),
        );
        let rebuilt_matches = scope_matches
            .then(|| original.plan(&plan.spec).map(|rebuilt| rebuilt == *plan))
            .transpose()?;
        if !pool_plan_authority_matches(scope_matches, rebuilt_matches) {
            return Err(rejected(
                "native pool configuration belongs to another authority",
            ));
        }
        original.configure(&plan.spec, replicas).await
    }

    pub(crate) async fn select_runtime(
        &self,
        request: &crate::provider::ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
    ) -> Result<Option<NativePoolBinding>> {
        self.select_runtime_with_cold_policy(request, image, home, false)
            .await
    }

    // formal: blocked — Select a pool for the original request and Home. | Provider identity codec, typed Home and Pod policy equality, resource formatting and provider reads | Preserve the validation order, exact legacy resource text and first eligible pool. | agent_sandbox::pool::selection_read_tests::legacy_selection_requires_exact_resources_image_and_home
    pub(crate) async fn select_runtime_with_cold_policy(
        &self,
        request: &crate::provider::ProviderSandboxRequest,
        image: &crate::RuntimeImage,
        home: &crate::HomeVolumeRequest,
        cold_canary: bool,
    ) -> Result<Option<NativePoolBinding>> {
        home.validate()?;
        let native_home = home.policy.is_native_vct();
        if !pool_selection_canary_allowed(cold_canary, native_home, home.policy.mounts_full_home())
        {
            return Err(rejected(
                "runtime canary pools require native full-home allocation",
            ));
        }
        let identity = crate::hosted::provider_request_identity(request)?;
        if !pool_selection_request_matches(
            &identity.sandbox_id,
            &home.sandbox_id,
            request.volumes.len(),
        ) {
            return Err(rejected("native pool selection has another home authority"));
        }
        if native_home {
            if !pool_selection_image_matches(&request.image.uri, &image.uri) {
                return Err(rejected(
                    "native cold allocation requires an admitted runtime image",
                ));
            }
            let quantity = |name: &str, suffix: &str| {
                request
                    .resource_limits
                    .get(name)
                    .and_then(|v| v.strip_suffix(suffix))
                    .and_then(|v| v.parse::<u32>().ok())
                    .ok_or_else(|| rejected("native resource quantity is invalid"))
            };
            let spec = NativePoolSpec {
                cold_canary,
                generation: 0,
                image: image.clone(),
                cpu_millis: quantity("cpu", "m")?,
                memory_mib: quantity("memory", "Mi")?,
                home: home.policy.clone(),
            };
            return self
                .exact_native_pool(&spec)
                .await
                .map(|pool| Some(pool.binding));
        }
        let policy = NativePoolPodPolicy::from(&self.config);
        let selected = self.inventory().await?.into_iter().find(|pool| {
            let spec = &pool.binding.spec;
            let cpu = format!("{}m", spec.cpu_millis);
            let memory = format!("{}Mi", spec.memory_mib);
            pool_selection_legacy_matches(
                (spec.cold_canary, &spec.image.uri, &request.image.uri),
                (
                    request.resource_limits.get("cpu").map(String::as_str),
                    &cpu,
                    request.resource_limits.get("memory").map(String::as_str),
                    &memory,
                ),
                (spec.home == home.policy, pool.binding.pod_policy == policy),
                (pool.observed, pool.desired_replicas, pool.ready_replicas),
            )
        });
        if let Some(pool) = selected {
            self.verify_binding(&pool.binding)
                .await
                .map(|_| Some(pool.binding))
        } else {
            Ok(None)
        }
    }

    /// New native reservations know their complete immutable configuration.
    /// Read that exact pair in one wave; historical pools remain discoverable
    /// through inventory and persisted bindings without delaying this selection.
    // formal: blocked — Read the exact immutable definitions in one wave. | Kubernetes named reads, rendered identity and Layer 3 provider errors | Keep template validation first. A missing ordinary pool with a reflector goes through warm pool v2. Canaries may use the legacy zero-target Create. | agent_sandbox::pool::selection_read_tests::native_selection_requires_v2_for_missing_ordinary_pool_with_reflector
    async fn exact_native_pool(&self, spec: &NativePoolSpec) -> Result<NativePoolStatus> {
        let desired_template = model::template(&self.config, spec)?;
        let template_name = desired_template.name_any();
        let pool_name = model::pool_name(&model::digest(&self.config, spec)?);
        let (template, pool) = tokio::join!(
            self.templates.get_opt(&template_name),
            self.pools.get_opt(&pool_name),
        );
        let template = template.map_err(api_error)?;
        if let Some(template) = &template {
            model::verify(template, &desired_template)?;
        }
        let Some(pool) = pool.map_err(api_error)? else {
            if !pool_missing_cold_can_create(self.reflector.is_some(), spec.cold_canary) {
                return Err(unavailable(
                    "native cold pool must be provisioned through warm pool v2",
                ));
            }
            // A zero-sized pool is the controller's cold-creation template.
            // Re-read before creation to preserve concurrent-create recovery.
            return self.ensure_cold_pool(spec).await;
        };
        let template = template.ok_or_else(|| rejected("native pool template is missing"))?;
        let replicas = target(&pool)?;
        require_canary_target(spec, replicas)?;
        let desired_pool = model::pool(&self.config, spec, &template, replicas)?;
        model::verify(&pool, &desired_pool)?;
        super::binding_resources::admitting(&pool)?;
        status(binding(&self.config, spec, &template, &pool)?, &pool)
    }

    /// Create a cold template without ever changing an administrator's replica target.
    // formal: blocked — Reuse or create a zero-target pool with its original template. | Kubernetes template and pool reads and creates | Preserve the original admission and compare the observed spec, Pod policy and template UID before returning. | agent_sandbox::pool::native_home_tests::cold_selection_creates_zero_pool_and_preserves_existing_target_without_seed
    async fn ensure_cold_pool(&self, spec: &NativePoolSpec) -> Result<NativePoolStatus> {
        let desired = model::template(&self.config, spec)?;
        let template = super::ensure_observed(&self.templates, &desired).await?;
        let desired = model::pool(&self.config, spec, &template, 0)?;
        let pool = match self
            .pools
            .get_opt(&desired.name_any())
            .await
            .map_err(api_error)?
        {
            Some(actual) => actual,
            None => super::create_observed(&self.pools, &desired).await?,
        };
        let status = self.discover(&pool).await?;
        super::binding_resources::admitting(&pool)?;
        if !pool_cold_authority_matches(
            status.binding.spec == *spec,
            status.binding.pod_policy == NativePoolPodPolicy::from(&self.config),
            template.metadata.uid.as_deref(),
            &status.binding.template_uid,
        ) {
            return Err(rejected("native cold pool authority changed"));
        }
        Ok(status)
    }

    /// Return a complete, bounded inventory. Readiness is useful only when the
    /// controller has observed the exact generation; it is not a reservation.
    // formal: blocked — Authorize cached or live inventory and sort the complete result. | Kubernetes reflector and provider inventory | Keep the synced cache ahead of the zero-list gate, forward the existing discovery, and sort only a completed scan. | agent_sandbox::pool::management_tests::inventory_requires_complete_consistent_nonduplicating_bounded_pages
    pub async fn inventory(&self) -> Result<Vec<NativePoolStatus>> {
        metrics::counter!(LEGACY_INVENTORY_CALLS).increment(1);
        let cache = self.reflector.as_deref().filter(|cache| cache.is_synced());
        match pool_inventory_source(cache, self.zero_list_enabled()) {
            PoolInventorySource::Cached(cache) => return Ok(cache.inventory_cached()),
            PoolInventorySource::WaitForCache => {
                return Err(unavailable("warm pool reflector not synced"));
            }
            PoolInventorySource::List => {}
        }
        let mut result =
            list_pool_inventory(&self.pools, &self.config.deployment, |pool| async move {
                self.discover_for_inventory(&pool).await
            })
            .await
            .map_err(pool_inventory_error)?;
        result.sort_by(|a, b| a.binding.name.cmp(&b.binding.name));
        Ok(result)
    }

    /// Select only the exact immutable image/resources/home and current Pod
    /// policy. The caller must persist this binding before creating a claim.
    // formal: blocked — Select the first pool with the exact recorded specification. | Reflector lookup, typed specification and policy equality, and provider binding verification | Use the original live counters and reverify the binding before returning it. | agent_sandbox::pool::management_tests::inventory_reconstructs_exact_bindings_and_selection_requires_current_ready_policy
    pub async fn select(&self, spec: &NativePoolSpec) -> Result<Option<NativePoolBinding>> {
        spec.validate()?;
        if let Some(cache) = self.reflector.as_deref().filter(|c| c.is_synced()) {
            let digest = model::digest(&self.config, spec)?;
            return Ok(cache.select_cached(&digest));
        }
        let policy = NativePoolPodPolicy::from(&self.config);
        let selected = self.inventory().await?.into_iter().find(|status| {
            pool_selection_matches(
                (
                    status.binding.spec == *spec,
                    status.binding.pod_policy == policy,
                ),
                (
                    status.observed,
                    status.desired_replicas,
                    status.ready_replicas,
                ),
            )
        });
        if let Some(status) = selected {
            self.verify_binding(&status.binding).await?;
            Ok(Some(status.binding))
        } else {
            Ok(None)
        }
    }

    /// Resize only a recorded original pool/template pair. In particular, a
    /// default-policy change, deletion or UID replacement never creates a pool.
    // formal: blocked — Resize the recorded pool with the original seed-check order. | Kubernetes bound-resource and seed reads, rendered pool and replica PATCH | Reject a bad target before reads and check the seed on positive resize after a healthy pair or spec drift. | agent_sandbox::pool::management_tests::resize_checks_seed_after_healthy_pair_or_drift_only
    pub async fn resize(
        &self,
        binding: &NativePoolBinding,
        replicas: u32,
    ) -> Result<NativePoolStatus> {
        if native_pool_target_value(Some(u64::from(replicas))).is_none() {
            return Err(rejected("native warm pool target exceeds its bound"));
        }
        require_canary_target(&binding.spec, replicas)?;
        let resources = self.bound_resources(binding).await;
        if pool_resize_checks_seed(
            replicas,
            resources.is_ok(),
            matches!(
                &resources,
                Err(crate::AdapterError::NativePoolConfigurationDrift)
            ),
        ) {
            self.verify_seed(&binding.spec.home).await?;
        }
        let (template, actual) = resources?;
        let config = model::binding_config(&self.config, binding);
        let desired = model::pool(&config, &binding.spec, &template, replicas)?;
        self.apply_target(actual, &desired)
            .await
            .and_then(|updated| status(binding.clone(), &updated))
    }

    // formal: blocked — Preserve Layer 3 errors for the verified original pair. | Kubernetes typed spec and retirement error conversion | Map the Adapter result once after its original template-first comparison. | agent_sandbox::pool::policy_read_tests::policy_binding_preserves_template_identity_and_pool_authority_errors
    pub(super) fn verify_pool_specs(
        template: &DynamicObject,
        desired_template: &DynamicObject,
        pool: &DynamicObject,
        desired_pool: &DynamicObject,
    ) -> Result<()> {
        verify_pool_spec_pair(template, desired_template, pool, desired_pool).map_err(|error| {
            match error {
                BoundPoolSpecError::Verification(error) => model::pool_verification_error(error),
                BoundPoolSpecError::Retiring => pool_target_error(PoolTargetError::Retiring),
            }
        })
    }

    // formal: blocked — Submit the original pool and desired target to the Adapter update. | Kubernetes response and existing Layer 3 error mapping | Preserve the replica target, identity preconditions and original provider error. | agent_sandbox::pool::management_tests::inventory_reconstructs_exact_bindings_and_selection_requires_current_ready_policy
    pub(super) async fn apply_target(
        &self,
        actual: DynamicObject,
        desired: &DynamicObject,
    ) -> Result<DynamicObject> {
        apply_pool_target(&self.pools, actual, desired)
            .await
            .map_err(pool_target_error)
    }
}

// formal: blocked — Preserve the original replica update error. | kube::Error and typed pool verification errors | Map each provider or verification failure only once and preserve the original refusal. | agent_sandbox::pool::management_tests::pool_target_errors_preserve_original_refusals
pub(super) fn pool_target_error(error: PoolTargetError) -> crate::AdapterError {
    match error {
        PoolTargetError::InvalidTarget => {
            rejected("native warm pool has an invalid replica target")
        }
        PoolTargetError::Retiring => rejected("native pool is retiring and refuses new admission"),
        PoolTargetError::Verification(error) => model::pool_verification_error(error),
        PoolTargetError::Provider(error) => api_error(error),
        PoolTargetError::Replaced => rejected("native pool UID changed during scaling"),
    }
}

// formal: blocked — Preserve the original list, discovery and snapshot errors. | kube::Error and Layer 3 AdapterError | Preserve provider and discovery payloads and the precise page refusal. | agent_sandbox::pool::management_tests::inventory_error_preserves_provider_and_page_dispositions
pub(super) fn pool_inventory_error(
    error: PoolInventoryError<crate::AdapterError>,
) -> crate::AdapterError {
    match error {
        PoolInventoryError::Provider(error) => api_error(error),
        PoolInventoryError::Discovery(error) => error,
        PoolInventoryError::Page(error) => match error {
            InventoryPageError::MissingVersion => {
                unavailable("native pool inventory has no resource version")
            }
            InventoryPageError::VersionChanged => {
                unavailable("native pool inventory changed between pages")
            }
            InventoryPageError::MissingIdentity | InventoryPageError::RepeatedIdentity => {
                rejected("native pool inventory repeats an identity")
            }
            InventoryPageError::IdentityLimit => {
                unavailable("native pool inventory exceeds its bound")
            }
            InventoryPageError::ContinuationDidNotAdvance => {
                unavailable("native pool inventory did not advance")
            }
            InventoryPageError::PageLimit => {
                unavailable("native pool inventory exceeds its page bound")
            }
        },
    }
}

pub(super) fn binding(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    template: &DynamicObject,
    pool: &DynamicObject,
) -> Result<NativePoolBinding> {
    Ok(NativePoolBinding {
        spec: spec.clone(),
        pod_policy: NativePoolPodPolicy::from(config),
        name: pool.name_any(),
        uid: pool
            .uid()
            .ok_or_else(|| rejected("native pool UID missing"))?,
        template_name: template.name_any(),
        template_uid: template
            .uid()
            .ok_or_else(|| rejected("native template UID missing"))?,
        config_sha256: model::digest(config, spec)?,
    })
}

// formal: blocked — Keep the original refusal for an invalid target. | Kubernetes replica field decoding in Adapter | Map an absent target to the existing rejected error. | agent_sandbox::pool::management_tests::snapshot_keeps_readiness_and_target_error_order
pub(super) fn target(pool: &DynamicObject) -> Result<u32> {
    native_pool_target(pool)
        .ok_or_else(|| rejected("native warm pool has an invalid replica target"))
}

// formal: blocked — Return the original observed generation and replica counts. | Kubernetes status and replica field decoding in Adapter | Preserve the readiness refusal before the target refusal. | agent_sandbox::pool::management_tests::snapshot_keeps_readiness_and_target_error_order
pub(super) fn status(binding: NativePoolBinding, pool: &DynamicObject) -> Result<NativePoolStatus> {
    let (observed, ready) = native_pool_ready(pool);
    let ready_replicas = ready.ok_or_else(|| unavailable("native pool readiness is invalid"))?;
    Ok(NativePoolStatus {
        binding,
        desired_replicas: target(pool)?,
        ready_replicas,
        observed,
    })
}

// formal: blocked — Preserve the zero target of an original canary. | Adapter native_pool_canary_target_allowed and the Layer 3 typed error | Pass the actual canary flag and target replicas to the proved rule and keep the original refusal. | agent_sandbox::pool::native_home_tests::image_selection_tests::canary_uses_zero_target_distinct_from_the_same_released_image
pub(super) fn require_canary_target(spec: &NativePoolSpec, replicas: u32) -> Result<()> {
    if native_pool_canary_target_allowed(spec.cold_canary, replicas) {
        Ok(())
    } else {
        Err(rejected("runtime canary pools have a zero spare target"))
    }
}
