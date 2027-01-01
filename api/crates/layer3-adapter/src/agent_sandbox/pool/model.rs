use kube::api::DynamicObject;
use serde::{Deserialize, Serialize};

pub(super) use super::home_origin::{digest, recorded_digest};

use super::{rejected, AgentSandboxConfig, Result};
use crate::{HomeVolumePolicy, HomeVolumeRequest, RuntimeImage};
pub(crate) use cma_sandbox_adapter::pool_model_verify::contains;
use cma_sandbox_adapter::{
    management_definition::{
        project_native_sandbox_spec, render_native_claim_resource, render_native_pool_resource,
        render_native_template_resource, NativeClaimResource, NativePoolResource, NativeTemplateNetwork,
        NativeTemplateRenderError, NativeTemplateResource,
    },
    management_plan_policy::{
        pool_retained_binding_matches, pool_spec_bytes_fit, pool_spec_fields_allowed,
        pool_spec_layout_allowed, PoolSpecFields,
    },
    management_selection::pool_selection_canary_allowed,
    management_status_policy::native_pool_target_value,
    management_target_policy::{
        pool_sandbox_selector_template, pool_template_network, NativeClaimFence, PoolTemplateNetwork,
    },
    native_vct_recovery_policy::native_recovery_claim_name,
    pool_model_verify::{self, PoolVerificationError},
};

pub(super) fn verify(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    pool_model_verify::verify(actual, desired).map_err(pool_verification_error)
}

pub(super) fn verify_identity(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    pool_model_verify::verify_identity(actual, desired).map_err(pool_verification_error)
}

pub(super) fn verify_spec(actual: &DynamicObject, desired: &DynamicObject) -> Result<()> {
    pool_model_verify::verify_spec(actual, desired).map_err(pool_verification_error)
}

pub(super) fn pool_verification_error(error: PoolVerificationError) -> crate::AdapterError {
    match error {
        PoolVerificationError::Identity => rejected("native pool resource identity does not match"),
        PoolVerificationError::ConfigurationDrift => {
            crate::AdapterError::NativePoolConfigurationDrift
        }
        PoolVerificationError::Conflict => {
            rejected("native pool resource conflicts with its recorded configuration")
        }
    }
}

pub(super) use cma_sandbox_adapter::management_target::POOL_OP_FENCE_ANNOTATION;
pub(super) use cma_sandbox_adapter::management_target_policy::{
    CLAIM_KEY_ANNOTATION, CLAIM_OP_FENCE_ANNOTATION, CLAIM_OP_ID_ANNOTATION,
};

fn is_zero_u64(value: &u64) -> bool {
    *value == 0
}

/// A native pool is defined by an immutable image, resources and initialized disk.
/// User-facing profiles and tenant runtime configuration never enter its template.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolSpec {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cold_canary: bool,
    /// Monotonic pool generation used when a retired configuration is intentionally recreated.
    /// Generation 0 is omitted on serialization so historical digests stay byte-identical.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub generation: u64,
    pub image: RuntimeImage,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub home: HomeVolumePolicy,
}

impl NativePoolSpec {
    /// True when two specs represent the same logical runtime shape regardless of generation.
    pub fn same_logical_shape(&self, other: &Self) -> bool {
        self.cold_canary == other.cold_canary
            && self.image == other.image
            && self.cpu_millis == other.cpu_millis
            && self.memory_mib == other.memory_mib
            && self.home == other.home
    }

    /// Return a copy of this spec bound to a specific pool generation.
    pub fn with_generation(&self, generation: u64) -> Self {
        let mut next = self.clone();
        next.generation = generation;
        next
    }

    pub fn validate(&self) -> Result<()> {
        self.validate_with(crate::runtime_bootstrap::admit_pool_image)
    }

    // formal: blocked — Validate the original pool spec in refusal order. | Runtime and Home policy validation, Serde encoding and Rust URI splitting | Forward the original Home and label observations, serialized byte count and raw image and storage fields to their checked rules. | agent_sandbox::pool::tests::pool_spec_refuses_invalid_inputs_in_the_original_order
    pub(super) fn validate_with(&self, admit_image: fn(&RuntimeImage) -> Result<()>) -> Result<()> {
        admit_image(&self.image)?;
        self.home.validate()?;
        if !pool_selection_canary_allowed(
            self.cold_canary,
            self.home.is_native_vct(),
            self.home.mounts_full_home(),
        ) {
            return Err(rejected(
                "runtime canary pools require native full-home allocation",
            ));
        }
        if !pool_spec_layout_allowed(
            self.home.mounts_full_home(),
            self.image
                .labels
                .get(crate::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL)
                .map(String::as_str),
            crate::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
        ) {
            return Err(rejected("image does not support full /home initialization"));
        }
        let encoded_bytes = serde_json::to_vec(self)
            .map_err(|_| rejected("invalid native pool configuration"))?
            .len();
        if !pool_spec_bytes_fit(encoded_bytes) {
            return Err(rejected("native pool configuration exceeds its bound"));
        }
        let Some((name, digest)) = self.image.uri.rsplit_once("@sha256:") else {
            return Err(rejected("pool image must be pinned by digest"));
        };
        if !pool_spec_fields_allowed(PoolSpecFields {
            uri: &self.image.uri,
            repository: name,
            digest_valid: crate::provider_finality::digest(digest),
            cpu_millis: self.cpu_millis,
            memory_mib: self.memory_mib,
            storage_class_valid: super::super::model::dns_label(&self.home.storage_class),
            native_home: self.home.is_native_vct(),
            seed_name_valid: super::super::model::dns_label(&self.home.template_name),
        }) {
            return Err(rejected("invalid native warm pool configuration"));
        }
        Ok(())
    }
}

/// Persist before creating a claim. Replacement pool/template UIDs cannot inherit it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolBinding {
    pub spec: NativePoolSpec,
    pub pod_policy: NativePoolPodPolicy,
    pub name: String,
    pub uid: String,
    pub template_name: String,
    pub template_uid: String,
    pub config_sha256: String,
}

pub type NativePoolStatus =
    cma_sandbox_adapter::management_status::NativePoolStatus<NativePoolBinding>;

/// Durable authority for one logical Sandbox/generation, recorded before claim I/O.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolClaimRequest {
    pub pool: NativePoolBinding,
    pub home: HomeVolumeRequest,
    pub runtime_generation: u64,
}

impl NativePoolClaimRequest {
    pub fn validate(&self) -> Result<()> {
        self.pool
            .spec
            .validate_with(super::home_origin::validate_recorded_image)?;
        if let Some(policy) = &self.pool.pod_policy.template_network_policy {
            policy.validate()?;
        }
        self.home.validate()?;
        if self.runtime_generation == 0
            || self.home.policy != self.pool.spec.home
            || !crate::provider_finality::digest(&self.pool.config_sha256)
            || !super::super::model::dns_label(&self.pool.pod_policy.service_account)
            || self
                .pool
                .pod_policy
                .runtime_class
                .as_ref()
                .is_some_and(|v| !super::super::model::dns_label(v))
            || self
                .pool
                .pod_policy
                .image_pull_secrets
                .iter()
                .any(|v| !super::super::model::dns_label(v))
            || [
                &self.pool.name,
                &self.pool.uid,
                &self.pool.template_name,
                &self.pool.template_uid,
            ]
            .into_iter()
            .any(|v| !super::super::model::dns_label(v))
        {
            return Err(rejected("invalid native pool claim authority"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolClaim {
    pub request: NativePoolClaimRequest,
    pub name: String,
    pub uid: String,
    pub resource_version: String,
    pub sandbox_name: Option<String>,
}

pub(super) fn template(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
) -> Result<DynamicObject> {
    template_inner(config, spec, false)
}

/// Warm Pool v2 `SandboxTemplate` decoupled from controller-managed `NetworkPolicy`.
/// Stamps `cma.io/netpol-profile` on `podTemplate.metadata.labels` so Pods bind to the
/// deployment-scoped static `NetworkPolicy` that outlives any superseded template.
pub(super) fn template_v2(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
) -> Result<DynamicObject> {
    template_inner(config, spec, true)
}

// formal: blocked — Render the admitted native template through Sandbox Adapter. | Existing retained digest and typed static policy qualification and Adapter Kubernetes rendering | Pass the original inputs and checked network route, qualify the explicit static label first, and return the original rendering errors. | agent_sandbox::pool::network_policy_tests::cold_template_accepts_crd_default_managed_while_v2_unmanaged_rejects_managed
fn template_inner(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    static_netpol: bool,
) -> Result<DynamicObject> {
    let hash = recorded_digest(config, spec)?;
    let name = template_name(&hash);
    let network = match pool_template_network(
        static_netpol,
        config.template_network_policy.as_ref(),
    ) {
        PoolTemplateNetwork::Static(Some(policy)) => {
            let sha = super::static_netpol::isolation_profile_sha256(policy)?;
            let label = super::static_netpol::profile_label_value(&sha)?;
            NativeTemplateNetwork::Static(Some(label.to_owned()))
        }
        PoolTemplateNetwork::Static(None) => NativeTemplateNetwork::Static(None),
        PoolTemplateNetwork::Managed(policy) => NativeTemplateNetwork::Managed(policy),
        PoolTemplateNetwork::Default => NativeTemplateNetwork::Default,
    };
    render_native_template_resource(
        NativeTemplateResource {
            name: &name,
            namespace: &config.namespace,
            deployment: &config.deployment,
            digest: &hash,
            digest_label: &hash[..52],
            home: &spec.home,
            image: &spec.image,
            cpu_millis: spec.cpu_millis,
            memory_mib: spec.memory_mib,
            service_account: &config.service_account,
            image_pull_secrets: &config.image_pull_secrets,
            runtime_class: config.runtime_class.as_deref(),
            fs_group_change_policy: config.template_fs_group_change_policy,
        },
        network,
    )
    .map_err(|error| match error {
        NativeTemplateRenderError::NetworkPolicy => {
            rejected("invalid native Template network policy")
        }
        NativeTemplateRenderError::Resource => rejected("invalid native pool resource"),
    })
}

/// Template-only extension fields are never submitted to the core Sandbox CRD.
/// New explicit policies pin the controller selector label on the Pod template.
// formal: no decision — Forward the original policy and binding name through the checked selector rule before projecting the template.
pub(super) fn sandbox_spec(
    template: &DynamicObject,
    binding: &NativePoolBinding,
) -> serde_json::Value {
    let selector_template = pool_sandbox_selector_template(
        binding.pod_policy.template_network_policy.as_ref(),
        &binding.template_name,
    );
    project_native_sandbox_spec(template, selector_template)
}

/// Warm Pool v2 Sandbox spec projection preserves the static policy label.
// formal: no decision — Project the v2 template with no legacy selector request.
pub(super) fn sandbox_spec_v2(template: &DynamicObject) -> serde_json::Value {
    project_native_sandbox_spec(template, None)
}

pub(super) fn pool(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    template: &DynamicObject,
    replicas: u32,
) -> Result<DynamicObject> {
    pool_inner(config, spec, template, replicas, None)
}

pub(super) fn pool_with_fence(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    template: &DynamicObject,
    replicas: u32,
    op_fence: u64,
) -> Result<DynamicObject> {
    pool_inner(config, spec, template, replicas, Some(op_fence))
}

// formal: blocked — Render the native pool definition after checking the requested target. | Existing digest and definition encoding and Adapter Kubernetes rendering | Preserve the target refusal before digest and definition evaluation and return the original resource decode error. | agent_sandbox::pool::reflector_cache_tests::v2_reconcile_uses_synchronized_absence_and_validates_fence_before_io
fn pool_inner(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    template: &DynamicObject,
    replicas: u32,
    op_fence: Option<u64>,
) -> Result<DynamicObject> {
    let Some(replicas) = native_pool_target_value(Some(u64::from(replicas))) else {
        return Err(rejected("native warm pool target exceeds its bound"));
    };
    let hash = recorded_digest(config, spec)?;
    let definition = super::management::definition(config, spec)?;
    render_native_pool_resource(
        NativePoolResource {
            name: &pool_name(&hash),
            namespace: &config.namespace,
            deployment: &config.deployment,
            digest: &hash,
            definition: &definition,
        },
        template,
        replicas,
        op_fence,
    )
    .map_err(|_| rejected("invalid native pool resource"))
}

pub(super) fn pool_name(digest: &str) -> String {
    format!("cma-pool-{}", &digest[..48])
}

pub(super) fn template_name(digest: &str) -> String {
    format!("cma-template-{}", &digest[..48])
}

pub(in crate::agent_sandbox) fn claim(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
) -> Result<DynamicObject> {
    claim_named(config, request, &request.home.sandbox_id)
}

/// Build the expected `SandboxClaim` for an already-persisted receipt, accepting either
/// the legacy v1 claim name or the deterministic Warm Pool v2 claim name.
// formal: blocked — Render the original Claim request and select its retained name. | Existing Kubernetes rendering and deterministic Claim name formation | Preserve the legacy Claim on a nonmatching observed name and replace its name only when the checked v2 name matches. | agent_sandbox::pool::tests::claim_receipt_uses_v2_only_for_the_original_name_and_refuses_changed_binding
pub(super) fn claim_for_receipt(
    config: &AgentSandboxConfig,
    receipt: &NativePoolClaim,
) -> Result<DynamicObject> {
    let mut desired = claim(config, &receipt.request)?;
    let v2_name = super::home_origin::v2_claim_name(
        &config.deployment,
        &receipt.request.home.sandbox_id,
        receipt.request.runtime_generation,
    );
    if native_recovery_claim_name(&receipt.name, &v2_name) {
        desired.metadata.name = Some(v2_name);
    }
    Ok(desired)
}

/// Build a Warm Pool v2 fenced `SandboxClaim` carrying deterministic `op_id`, `op_fence`,
/// and `claim_key` annotations for idempotent creation and quiescence cleanup.
// formal: blocked — Qualify and render the exact fenced Claim. | Retained binding and deterministic Claim name, then Adapter Kubernetes rendering | Preserve binding refusal first and check the exact supplied and expected name through native_recovery_claim_name before encoding the original fence. | agent_sandbox::pool::tests::claim_receipt_uses_v2_only_for_the_original_name_and_refuses_changed_binding
pub(super) fn claim_v2(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
    fence: &super::v2_claim::V2ClaimFence,
) -> Result<DynamicObject> {
    validate_claim_binding(config, request)?;
    let expected_name = super::home_origin::v2_claim_name(
        &config.deployment,
        &request.home.sandbox_id,
        request.runtime_generation,
    );
    if !native_recovery_claim_name(&fence.claim_name, &expected_name) {
        return Err(rejected(
            "native v2 claim name does not match deterministic claim key",
        ));
    }
    render_claim(
        config,
        request,
        &fence.claim_name,
        Some(NativeClaimFence {
            op_id: &fence.op_id,
            op_fence: fence.op_fence,
            claim_key: &fence.claim_key,
        }),
    )
}

// formal: blocked — Qualify the original binding and render its legacy Claim. | Retained binding and deterministic legacy name, then Adapter Kubernetes rendering | Validate the binding first and preserve the legacy name and absent fence. | agent_sandbox::pool::tests::claim_has_no_cold_overrides_and_pins_receipted_identity_across_retries_and_deletion
pub(super) fn claim_named(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
    sandbox_id: &str,
) -> Result<DynamicObject> {
    validate_claim_binding(config, request)?;
    let name =
        super::home_origin::claim_name(&config.deployment, sandbox_id, request.runtime_generation)?;
    render_claim(config, request, &name, None)
}

// formal: blocked — Validate the retained request and rebuild its original binding identity. | Typed request validation and retained digest and naming | Preserve the original validation and digest failures, then check all three supplied identity fields and both validated UIDs. | agent_sandbox::pool::tests::claim_receipt_uses_v2_only_for_the_original_name_and_refuses_changed_binding
fn validate_claim_binding(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
) -> Result<()> {
    request.validate()?;
    let original_config = binding_config(config, &request.pool);
    let retained = &request.pool;
    let digest = recorded_digest(&original_config, &retained.spec)?;
    if !pool_retained_binding_matches(
        (&retained.config_sha256, &retained.template_name, &retained.name),
        (
            &digest,
            &template_name(&retained.config_sha256),
            &pool_name(&retained.config_sha256),
        ),
        (&retained.template_uid, &retained.uid),
    ) {
        return Err(rejected(
            "native pool binding belongs to another configuration",
        ));
    }
    Ok(())
}

pub(super) fn binding_config(
    current: &AgentSandboxConfig,
    binding: &NativePoolBinding,
) -> AgentSandboxConfig {
    // A deployment setting change may affect new pools; existing reservations
    // retain the exact service account, runtime class and image pull policy.
    AgentSandboxConfig {
        runtime_class: binding.pod_policy.runtime_class.clone(),
        service_account: binding.pod_policy.service_account.clone(),
        image_pull_secrets: binding.pod_policy.image_pull_secrets.clone(),
        template_network_policy: binding.pod_policy.template_network_policy.clone(),
        template_fs_group_change_policy: binding.pod_policy.fs_group_change_policy,
        ..current.clone()
    }
}

// formal: blocked — Encode the original admitted Claim and pass it to the provider renderer. | Retained request digest, Serde and Adapter Kubernetes rendering | Preserve digest errors before request encoding errors and the original provider decode refusal. | agent_sandbox::pool::v2_claim_tests::claim_and_adopt_once_obeys_http_budget_rejects_contract3_and_replays_idempotently
fn render_claim(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
    name: &str,
    fence: Option<NativeClaimFence<'_>>,
) -> Result<DynamicObject> {
    let digest = crate::provider_request_digest(request)?;
    let encoded =
        serde_json::to_string(request).map_err(|_| rejected("invalid pool claim request"))?;
    render_native_claim_resource(
        NativeClaimResource {
            name,
            namespace: &config.namespace,
            deployment: &config.deployment,
            pool_name: &request.pool.name,
            request_digest: &digest,
            request: &encoded,
        },
        fence,
    )
    .map_err(|_| rejected("invalid native pool resource"))
}

pub type NativePoolPodPolicy =
    cma_sandbox_adapter::native_pool_pod_policy::NativePoolPodPolicy<
        super::super::NativeTemplateNetworkPolicy,
    >;

impl From<&AgentSandboxConfig> for NativePoolPodPolicy {
    // formal: no decision — Copy the original native template fields, including absence.
    fn from(config: &AgentSandboxConfig) -> Self {
        Self {
            runtime_class: config.runtime_class.clone(),
            service_account: config.service_account.clone(),
            image_pull_secrets: config.image_pull_secrets.clone(),
            template_network_policy: config.template_network_policy.clone(),
            fs_group_change_policy: config.template_fs_group_change_policy,
        }
    }
}
