use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub(super) use super::home_origin::{digest, recorded_digest};

use super::{rejected, AgentSandboxConfig, Result, API_VERSION, DIGEST_ANNOTATION, OWNER_LABEL};
use crate::{HomeVolumePolicy, HomeVolumeRequest, RuntimeImage};
pub(crate) use cma_sandbox_adapter::pool_model_verify::contains;
use cma_sandbox_adapter::pool_model_verify::{self, PoolVerificationError};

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
pub(super) const CLAIM_OP_ID_ANNOTATION: &str = "cma/op-id";
pub(super) const CLAIM_OP_FENCE_ANNOTATION: &str = "cma/op-fence";
pub(super) const CLAIM_KEY_ANNOTATION: &str = "cma/pool-claim-key";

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

    pub(super) fn validate_with(&self, admit_image: fn(&RuntimeImage) -> Result<()>) -> Result<()> {
        admit_image(&self.image)?;
        self.home.validate()?;
        if self.cold_canary && !(self.home.is_native_vct() && self.home.mounts_full_home()) {
            return Err(rejected(
                "runtime canary pools require native full-home allocation",
            ));
        }
        if self.home.mounts_full_home()
            && self
                .image
                .labels
                .get(crate::runtime_bootstrap::RUNTIME_HOME_LAYOUT_LABEL)
                .map(String::as_str)
                != Some(crate::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION)
        {
            return Err(rejected("image does not support full /home initialization"));
        }
        if serde_json::to_vec(self)
            .map_err(|_| rejected("invalid native pool configuration"))?
            .len()
            > 64 * 1024
        {
            return Err(rejected("native pool configuration exceeds its bound"));
        }
        let Some((name, digest)) = self.image.uri.rsplit_once("@sha256:") else {
            return Err(rejected("pool image must be pinned by digest"));
        };
        if name.is_empty()
            || !crate::provider_finality::digest(digest)
            || self.image.uri.len() > 2048
            || self.image.uri.chars().any(char::is_whitespace)
            || !(1..=1_048_576).contains(&self.cpu_millis)
            || !(1..=1_048_576).contains(&self.memory_mib)
            || !super::super::model::dns_label(&self.home.storage_class)
            || (!self.home.is_native_vct()
                && !super::super::model::dns_label(&self.home.template_name))
        {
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NativePoolStatus {
    pub binding: NativePoolBinding,
    pub desired_replicas: u32,
    /// Zero until the controller reports the current pool generation.
    pub ready_replicas: u32,
    pub observed: bool,
}

impl NativePoolStatus {
    pub fn has_ready_spare(&self) -> bool {
        self.observed && self.desired_replicas > 0 && self.ready_replicas > 0
    }
}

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

fn template_inner(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    static_netpol: bool,
) -> Result<DynamicObject> {
    let hash = recorded_digest(config, spec)?;
    let name = format!("cma-template-{}", &hash[..48]);
    let labels = json!({OWNER_LABEL:config.deployment,"cma/pool-config":&hash[..52]});
    let mut pod_labels = labels.clone();
    if static_netpol {
        if let Some(policy) = &config.template_network_policy {
            let sha = super::static_netpol::isolation_profile_sha256(policy)?;
            pod_labels[super::static_netpol::STATIC_NETPOL_LABEL] =
                json!(super::static_netpol::profile_label_value(&sha)?);
        }
    }
    let mounts: Vec<_> = [
        (spec.home.mount_path("/home/cma"), "home"),
        ("/var/lib/cma-runtime", "state"),
        ("/var/lib/cma-transfer", "transfer"),
    ]
    .into_iter()
    .map(|(path, sub)| json!({"name":"home","mountPath":path,"subPath":sub,"readOnly":false}))
    .collect();
    let pulls: Vec<_> = config
        .image_pull_secrets
        .iter()
        .map(|name| json!({"name":name}))
        .collect();
    let resources =
        json!({"cpu":format!("{}m",spec.cpu_millis),"memory":format!("{}Mi",spec.memory_mib)});
    let mut pod = json!({
        "metadata":{"labels":pod_labels},"spec":{
            "automountServiceAccountToken":false,"serviceAccountName":config.service_account,
            "restartPolicy":"Always","imagePullSecrets":pulls,
            "hostNetwork":false,"hostPID":false,"hostIPC":false,"shareProcessNamespace":false,
            "initContainers":[],"ephemeralContainers":[],
            "securityContext":{"runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,"fsGroup":10001},
            "containers":[{"name":"runtime","image":spec.image.uri,
                "command":["/usr/local/bin/layer4-runtime","--wait-for-assignment"],"args":[],
                "env":[{"name":"CHRONO_RUNTIME_POD_UID","valueFrom":{"fieldRef":{"apiVersion":"v1","fieldPath":"metadata.uid"}}}],
                "envFrom":[],"resources":{"requests":resources,"limits":resources},
                "ports":[{"name":"control","containerPort":9090}],
                "readinessProbe":{"exec":{"command":["/usr/bin/test","-S",crate::runtime_bootstrap::RUNTIME_BOOTSTRAP_SOCKET]},"periodSeconds":1,"timeoutSeconds":5},
                "securityContext":{"allowPrivilegeEscalation":false,"privileged":false,
                    "runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,
                    "seccompProfile":{"type":"RuntimeDefault"},"capabilities":{"drop":["ALL"],"add":[]}},
                "volumeDevices":[],
                "volumeMounts":mounts}]
        }
    });
    if let Some(class) = &config.runtime_class {
        pod["spec"]["runtimeClassName"] = json!(class);
    }
    if let Some(policy) = config.template_fs_group_change_policy {
        pod["spec"]["securityContext"]["fsGroupChangePolicy"] = json!(policy);
    }
    let mut template = json!({"apiVersion":API_VERSION,"kind":"SandboxTemplate",
        "metadata":{"name":name,"namespace":config.namespace,"labels":labels,
            "annotations":{DIGEST_ANNOTATION:hash}},
        "spec":{"service":false,"podTemplate":pod,"volumeClaimTemplatesPolicy":"Disallowed",
            "volumeClaimTemplates":[{"metadata":{"name":"home","labels":{"cma/pool-config":&hash[..52]},
                "annotations":{"cma/pool-seed-uid":spec.home.template_generation}},
                "spec":{"accessModes":["ReadWriteOncePod"],"volumeMode":"Filesystem",
                    "storageClassName":spec.home.storage_class,
                    "resources":{"requests":{"storage":format!("{}Gi",spec.home.capacity_gib)}},
                    "dataSource":{"apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot","name":spec.home.template_name}}}]}});
    if spec.home.is_native_vct() {
        template["spec"]["volumeClaimTemplates"][0]["spec"]
            .as_object_mut()
            .unwrap()
            .remove("dataSource");
        template["spec"]["volumeClaimTemplates"][0]["metadata"]["annotations"] =
            json!({"cma/home-layout":spec.home.native_layout()});
        let initialize = if spec.home.mounts_full_home() {
            "--initialize-home-tree"
        } else {
            "--initialize-home"
        };
        template["spec"]["podTemplate"]["spec"]["initContainers"] = json!([{
            "name":"initialize-home","image":spec.image.uri,
            "command":["/usr/local/bin/layer4-runtime",initialize,"/mnt/cma-home"],
            "args":[],"env":[],"envFrom":[],
            "securityContext":{"allowPrivilegeEscalation":false,"privileged":false,
                "runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,
                "seccompProfile":{"type":"RuntimeDefault"},"capabilities":{"drop":["ALL"]}},
            "resources":{"requests":{"cpu":"10m","memory":"16Mi"},
                "limits":{"cpu":format!("{}m",spec.cpu_millis.max(100)),"memory":format!("{}Mi",spec.memory_mib.max(64))}},
            "volumeMounts":[{"name":"home","mountPath":"/mnt/cma-home","readOnly":false}]
        }]);
    }
    if static_netpol {
        template["spec"]["networkPolicyManagement"] = json!("Unmanaged");
    } else if let Some(policy) = &config.template_network_policy {
        template["spec"]["networkPolicyManagement"] = json!("Managed");
        template["spec"]["networkPolicy"] = serde_json::to_value(policy)
            .map_err(|_| rejected("invalid native Template network policy"))?;
    }
    decode(template)
}

/// Template-only extension fields are never submitted to the core Sandbox CRD.
/// New explicit policies pin the controller selector label on the Pod template.
pub(super) fn sandbox_spec(
    template: &DynamicObject,
    binding: &NativePoolBinding,
) -> serde_json::Value {
    let mut spec = sandbox_spec_v2(template);
    if binding.pod_policy.template_network_policy.is_some() {
        spec["podTemplate"]["metadata"]["labels"]["agents.x-k8s.io/sandbox-template-ref-hash"] =
            json!(super::super::pods::name_hash(&binding.template_name));
    }
    spec
}

/// Warm Pool v2 Sandbox spec projection: strips template-only fields and retains
/// `cma.io/netpol-profile` without injecting `sandbox-template-ref-hash`.
pub(super) fn sandbox_spec_v2(template: &DynamicObject) -> serde_json::Value {
    let mut spec = template.data["spec"].clone();
    for key in [
        "volumeClaimTemplatesPolicy",
        "networkPolicyManagement",
        "networkPolicy",
    ] {
        spec.as_object_mut().unwrap().remove(key);
    }
    spec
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

fn pool_inner(
    config: &AgentSandboxConfig,
    spec: &NativePoolSpec,
    template: &DynamicObject,
    replicas: u32,
    op_fence: Option<u64>,
) -> Result<DynamicObject> {
    if replicas > 1000 {
        return Err(rejected("native warm pool target exceeds its bound"));
    }
    let hash = recorded_digest(config, spec)?;
    let mut annotations = json!({
        DIGEST_ANNOTATION: hash,
        "cma/pool-template-uid": template.uid(),
        super::DEFINITION_ANNOTATION: super::management::definition(config, spec)?,
    });
    if let Some(fence) = op_fence {
        annotations[POOL_OP_FENCE_ANNOTATION] = json!(fence.to_string());
    }
    decode(json!({"apiVersion":API_VERSION,"kind":"SandboxWarmPool",
        "metadata":{"name":pool_name(&hash),"namespace":config.namespace,
            "labels":{OWNER_LABEL:config.deployment},
            "annotations":annotations},
        "spec":{"replicas":replicas,"sandboxTemplateRef":{"name":template.name_any()},
            "updateStrategy":{"type":"OnReplenish"}}}))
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
    if receipt.name == v2_name {
        desired.metadata.name = Some(v2_name);
    }
    Ok(desired)
}

/// Build a Warm Pool v2 fenced `SandboxClaim` carrying deterministic `op_id`, `op_fence`,
/// and `claim_key` annotations for idempotent creation and quiescence cleanup.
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
    if fence.claim_name != expected_name {
        return Err(rejected(
            "native v2 claim name does not match deterministic claim key",
        ));
    }
    decode(json!({"apiVersion":API_VERSION,"kind":"SandboxClaim",
        "metadata":{"name":fence.claim_name,"namespace":config.namespace,
            "labels":{OWNER_LABEL:config.deployment},
            "annotations":{
                DIGEST_ANNOTATION:crate::provider_request_digest(request)?,
                "cma/pool-claim-request":serde_json::to_string(request).map_err(|_|rejected("invalid pool claim request"))?,
                CLAIM_OP_ID_ANNOTATION:fence.op_id,
                CLAIM_OP_FENCE_ANNOTATION:fence.op_fence.to_string(),
                CLAIM_KEY_ANNOTATION:fence.claim_key,
            }},
        "spec":{"warmPoolRef":{"name":request.pool.name}}}))
}

pub(super) fn claim_named(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
    sandbox_id: &str,
) -> Result<DynamicObject> {
    validate_claim_binding(config, request)?;
    let name =
        super::home_origin::claim_name(&config.deployment, sandbox_id, request.runtime_generation)?;
    decode(json!({"apiVersion":API_VERSION,"kind":"SandboxClaim",
        "metadata":{"name":name,"namespace":config.namespace,"labels":{OWNER_LABEL:config.deployment},
            "annotations":{DIGEST_ANNOTATION:crate::provider_request_digest(request)?,
                "cma/pool-claim-request":serde_json::to_string(request).map_err(|_|rejected("invalid pool claim request"))?}},
        // env or claim-level VCTs bypass upstream warm allocation. Neither belongs here.
        "spec":{"warmPoolRef":{"name":request.pool.name}}}))
}

fn validate_claim_binding(
    config: &AgentSandboxConfig,
    request: &NativePoolClaimRequest,
) -> Result<()> {
    request.validate()?;
    let original_config = binding_config(config, &request.pool);
    if request.pool.config_sha256 != recorded_digest(&original_config, &request.pool.spec)?
        || request.pool.name != pool_name(&request.pool.config_sha256)
        || request.pool.template_name != template_name(&request.pool.config_sha256)
    {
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

fn decode(value: serde_json::Value) -> Result<DynamicObject> {
    serde_json::from_value(value).map_err(|_| rejected("invalid native pool resource"))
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
