use super::{rejected, OWNER_LABEL, RUNTIME_LABEL, SPEC_ANNOTATION};
use crate::lifecycle_policy::{
    allocation_sandbox_key_matches, sandbox_deployment_allowed, sandbox_handle_identity_allowed,
    sandbox_provider_request_allowed, sandbox_resource_size_allowed,
};
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::provider_finality::provider_request_digest;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::Result;
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::json;
use std::collections::BTreeMap;

pub use crate::model_pod_binding::PodBinding;
use crate::{model_pod_binding, pod_binding_policy::PodBindingError};

// formal: blocked — Decode the original retained native Home before testing its generation. | Serde and NativePoolHomeOrigin | A malformed origin gives false and the original generation goes to the native resume policy. | agent_sandbox::native::model::tests::invalid_resume_origin_never_supplies_authority
fn validates_resume(encoded: &str, generation: u64) -> bool {
    serde_json::from_str::<super::NativePoolHomeOrigin>(encoded)
        .is_ok_and(|origin| super::pool::is_resumed_native_vct_generation(&origin, generation))
}

// formal: no decision — Supply the original retained Home decoder to the existing resumed-member observation.
pub(super) fn is_resumed_native_vct_running(object: &DynamicObject) -> bool {
    model_pod_binding::is_resumed_native_vct_running(object, validates_resume)
}

// formal: no decision — Forward the observed Sandbox and Pod to the original binding and carry its typed error.
pub(super) fn pod_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::pod_binding(object, pod).map_err(binding_error)
}

#[cfg(test)]
// formal: no decision — Forward the original fixture inputs to the same started-Pod observation.
pub(super) fn pod_started_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::pod_started_binding(object, pod).map_err(binding_error)
}

// formal: no decision — Supply the original member, Pod, retained decoder and readiness predicate.
pub(super) fn runtime_pod_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::runtime_pod_binding(object, pod, validates_resume, ready)
        .map_err(binding_error)
}

// formal: no decision — Send the original provider objects through the existing optional retirement binding.
pub(super) fn retirement_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<Option<PodBinding>> {
    model_pod_binding::retirement_pod_binding(object, pod).map_err(binding_error)
}

// formal: blocked — Carry each raw Pod binding error into its original Adapter category. | PodBindingError and Adapter error types | Preserve the two distinct error categories and exact diagnostic text. | agent_sandbox::native::model::tests::binding_error_preserves_the_two_original_categories
fn binding_error(error: PodBindingError) -> cma_sandbox_contract::error::AdapterError {
    match error {
        PodBindingError::Rejected(message) => rejected(message),
        PodBindingError::Unavailable(message) => super::unavailable(message),
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct AgentSandboxConfig {
    pub namespace: String,
    pub deployment: String,
    pub runtime_class: Option<String>,
    pub service_account: String,
    pub image_pull_secrets: Vec<String>,
    pub template_network_policy: Option<super::NativeTemplateNetworkPolicy>,
    pub template_fs_group_change_policy: Option<super::NativeFsGroupChangePolicy>,
    pub native_claim_guard_enabled: bool,
    pub native_resume_placement_enabled: bool,
    pub runtime_startup_breaker_enabled: bool,
    pub control_key: String,
}

impl std::fmt::Debug for AgentSandboxConfig {
    // formal: no decision — Render the fixed configuration fields with a literal redaction for the control key.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentSandboxConfig")
            .field("namespace", &self.namespace)
            .field("deployment", &self.deployment)
            .field("runtime_class", &self.runtime_class)
            .field("service_account", &self.service_account)
            .field("image_pull_secrets", &self.image_pull_secrets)
            .field("template_network_policy", &self.template_network_policy)
            .field(
                "template_fs_group_change_policy",
                &self.template_fs_group_change_policy,
            )
            .field("control_key", &"<redacted>")
            .field(
                "native_claim_guard_enabled",
                &self.native_claim_guard_enabled,
            )
            .field(
                "native_resume_placement_enabled",
                &self.native_resume_placement_enabled,
            )
            .field(
                "runtime_startup_breaker_enabled",
                &self.runtime_startup_breaker_enabled,
            )
            .finish()
    }
}

impl AgentSandboxConfig {
    // formal: blocked — Validate the typed network policy before admitting the original deployment configuration. | Wire network policy and Adapter error conversion | Feed the original names, optional class, every pull secret and the control key byte length to sandbox_deployment_allowed. | agent_sandbox::native::model::tests::deployment_admission_checks_each_original_field
    pub fn validate(&self) -> Result<()> {
        if let Some(policy) = &self.template_network_policy {
            policy.validate()?;
        }
        let pull_secrets: Vec<_> = self.image_pull_secrets.iter().map(String::as_str).collect();
        if !sandbox_deployment_allowed(
            dns_label(&self.namespace),
            crate::native_home_snapshot_validation::label_value(&self.deployment),
            dns_label(&self.service_account),
            self.runtime_class.as_deref().map(dns_label),
            crate::pool_claim_admission::pool_claim_pull_secrets_valid(&pull_secrets),
            self.control_key.len(),
        ) {
            return Err(rejected("invalid agent-sandbox deployment configuration"));
        }
        Ok(())
    }
}

pub(super) use cma_runtime_wire::agent_sandbox::model::dns_label;

// formal: blocked — Construct the native handle using the original Kubernetes name and UID. | Kubernetes ResourceExt and Rust formatting | Missing UID retains its own refusal and the formatted handle passes through the same parser. | agent_sandbox::native::model::tests::native_handle_requires_the_original_name_and_uid
pub(crate) fn handle(object: &DynamicObject) -> Result<RuntimeHandle> {
    let name = object.name_any();
    let uid = object
        .uid()
        .ok_or_else(|| rejected("Sandbox UID missing"))?;
    let value = RuntimeHandle(format!("agent-sandbox:{name}:{uid}"));
    parse_handle(&value)?;
    Ok(value)
}

/// Physical native member aliases for conservative startup scheduling only.
/// This parsing grants no ownership; adoption must still prove the current object.
// formal: core — Apply the existing native provider prefix to the original handle bytes before parsing the alias. | hosted::runtime_route_policy::native_runtime_handle
pub fn native_member_identity(handle: &RuntimeHandle) -> Result<Option<(&str, &str)>> {
    if crate::runtime_route_policy::native_runtime_handle(handle.0.as_bytes()) {
        parse_handle(handle).map(Some)
    } else {
        Ok(None)
    }
}

// formal: blocked — Parse the original native handle before qualifying the two borrowed components. | Rust str prefix and split | Preserve the malformed handle refusal before applying sandbox_handle_identity_allowed to the exact name and UID. | agent_sandbox::native::model::tests::native_handle_requires_the_original_name_and_uid
pub(crate) fn parse_handle(value: &RuntimeHandle) -> Result<(&str, &str)> {
    let (name, uid) = value
        .0
        .strip_prefix("agent-sandbox:")
        .and_then(|s| s.split_once(':'))
        .ok_or_else(|| rejected("invalid agent-sandbox runtime handle"))?;
    if !sandbox_handle_identity_allowed(dns_label(name), dns_label(uid)) {
        return Err(rejected("invalid Sandbox name or UID"));
    }
    Ok((name, uid))
}

/// Decode the logical key to the Sandbox ID used by the provider name hash.
/// Keeping the same provider projection also finds historical allocations.
// formal: core — Apply the original Sandbox ID and parsed allocation key suffix to the matching rule. | agent_sandbox::lifecycle_policy::allocation_sandbox_key_matches
pub(super) fn allocation_sandbox_id<'a>(key: &'a str, sandbox_id: &str) -> Result<&'a str> {
    let parsed = key.strip_prefix("sbx-");
    parsed
        .filter(|_| allocation_sandbox_key_matches(parsed, sandbox_id))
        .ok_or_else(|| rejected("native allocation key belongs to another Sandbox"))
}

// formal: blocked — Derive the same provider name from the original three runtime identity annotations. | Ordered Rust map and Wire provider fingerprint | Require all three entries before using the optional allocation suffix and retain the original name for the same identity. | agent_sandbox::native::model::tests::logical_native_key_preserves_the_provider_name_and_binds_the_sandbox
pub(super) fn name(request: &ProviderSandboxRequest) -> Result<String> {
    let mut identity: BTreeMap<_, _> = [OWNER_LABEL, "cma/sandbox", "cma/runtime-generation"]
        .into_iter()
        .map(|key| {
            request
                .metadata
                .get(key)
                .map(|v| (key, v.as_str()))
                .ok_or_else(|| rejected("CMA runtime identity is missing"))
        })
        .collect::<Result<_>>()?;
    if let Some(key) = request
        .metadata
        .get(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY)
    {
        let sandbox_id = allocation_sandbox_id(key, identity["cma/sandbox"])?;
        identity.insert("cma/sandbox", sandbox_id);
    }
    Ok(format!(
        "cma-{}",
        &provider_request_digest(&identity)?[..56]
    ))
}

#[cfg(test)]
// formal: no decision — Compose the same fixture name and provider object renderer.
pub(super) fn desired(
    config: &AgentSandboxConfig,
    request: &ProviderSandboxRequest,
    control_token: &str,
) -> Result<DynamicObject> {
    desired_at(config, request, control_token, &name(request)?)
}

// formal: blocked — Render the original Kubernetes Sandbox for the admitted provider request. | Runtime Wire digest, Kubernetes JSON and typed volume rendering | Pass original ownership, command length and prohibited fields to the policy before rendering, and keep the original volume and resource checks. | agent_sandbox::native::model::tests::native_sandbox_rendering_checks_original_request_authority
pub(super) fn desired_at(
    config: &AgentSandboxConfig,
    request: &ProviderSandboxRequest,
    control_token: &str,
    name: &str,
) -> Result<DynamicObject> {
    config.validate()?;
    if !dns_label(name) {
        return Err(rejected("invalid retained Sandbox name"));
    }
    request.validate_volumes()?;
    if !sandbox_provider_request_allowed(
        request.metadata.get(OWNER_LABEL).map(String::as_str),
        &config.deployment,
        request.entrypoint.len(),
        request.timeout.is_some(),
        request.env.contains_key("CHRONO_RUNTIME_CONTROL_TOKEN"),
    ) {
        return Err(rejected(
            "Sandbox request has invalid ownership, command or lifecycle configuration",
        ));
    }
    let (_, digest) = request
        .image
        .uri
        .rsplit_once("@sha256:")
        .ok_or_else(|| rejected("runtime image must be pinned by digest"))?;
    if !cma_runtime_wire::provider_finality::digest(digest) {
        return Err(rejected("invalid runtime image digest"));
    }
    let cpu = resource(request, "cpu", "m")?;
    let memory = resource(request, "memory", "Mi")?;
    let labels = json!({OWNER_LABEL: config.deployment, RUNTIME_LABEL: name});
    let env: Vec<_> = request
        .env
        .iter()
        .map(|(name, value)| json!({"name":name,"value":value}))
        .chain(std::iter::once(
            json!({"name":"CHRONO_RUNTIME_CONTROL_TOKEN", "value":control_token}),
        ))
        .collect();
    let volumes: Vec<_> = request.volumes.iter().map(|v| json!({"name":v.name,"persistentVolumeClaim":{"claimName":v.pvc.claim_name,"readOnly":v.read_only}})).collect();
    let mounts: Vec<_> = request
        .volumes
        .iter()
        .map(|v| {
            let mut mount = json!({"name":v.name,"mountPath":v.mount_path,"readOnly":v.read_only});
            if let Some(path) = &v.sub_path {
                mount["subPath"] = json!(path);
            }
            mount
        })
        .collect();
    let pull: Vec<_> = config
        .image_pull_secrets
        .iter()
        .map(|name| json!({"name":name}))
        .collect();
    let mut spec = json!({
        "service":false,"operatingMode":"Running",
        "podTemplate":{"metadata":{"labels":labels},"spec":{
            "automountServiceAccountToken":false,"serviceAccountName":config.service_account,
            "restartPolicy":"Always","imagePullSecrets":pull,
            "securityContext":{"runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,"fsGroup":10001},
            "containers":[{"name":"runtime","image":request.image.uri,"command":request.entrypoint,
                "env":env,"resources":{"requests":{"cpu":cpu,"memory":memory},"limits":{"cpu":cpu,"memory":memory}},
                "ports":[{"name":"control","containerPort":9090}],
                "readinessProbe":{"tcpSocket":{"port":9090},"periodSeconds":1},
                "securityContext":{"allowPrivilegeEscalation":false,"capabilities":{"drop":["ALL"]}},
                "volumeMounts":mounts}],"volumes":volumes}}
    });
    if let Some(class) = &config.runtime_class {
        spec["podTemplate"]["spec"]["runtimeClassName"] = json!(class);
    }
    let mut annotations = request.metadata.clone();
    if let Some(key) = annotations.remove(ProviderSandboxRequest::NATIVE_ALLOCATION_KEY) {
        let sandbox_id = annotations
            .get("cma/sandbox")
            .ok_or_else(|| rejected("CMA runtime identity is missing"))?;
        allocation_sandbox_id(&key, sandbox_id)?;
    }
    annotations.insert(
        SPEC_ANNOTATION.into(),
        provider_request_digest(&spec)?,
    );
    super::funding::apply(&mut spec, request.funded_until)?;
    serde_json::from_value(json!({"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
        "metadata":{"name":name,"namespace":config.namespace,"labels":labels,"annotations":annotations},"spec":spec}))
        .map_err(|_| rejected("cannot encode Sandbox resource"))
}

// formal: blocked — Parse the original provider quantity and preserve its literal unit. | Unsigned decimal parser and provider request | Pass the actual optional parsed quantity to the checked size rule and return the original string. | agent_sandbox::native::model::tests::native_resource_preserves_the_original_quantity_range_and_text
fn resource<'a>(request: &'a ProviderSandboxRequest, key: &str, unit: &str) -> Result<&'a str> {
    let value = request
        .resource_limits
        .get(key)
        .ok_or_else(|| rejected("CPU and memory are required"))?;
    let quantity = value.strip_suffix(unit).and_then(|s| s.parse::<u64>().ok());
    if !sandbox_resource_size_allowed(quantity) {
        return Err(rejected("invalid resource size"));
    }
    Ok(value)
}

// formal: blocked — Compare the original provider spec annotations using the same legacy probe compatibility. | Kubernetes objects and the typed Contract error conversion | Forward the original actual and desired objects. | agent_sandbox::native::model::tests::legacy_probe_compatibility_continues_to_check_the_provider_fingerprint
pub(super) fn spec_annotation_matches(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<bool> {
    crate::sandbox_model::sandbox_spec_annotation_matches(actual, desired)
        .map_err(Into::into)
}

// formal: blocked — Fingerprint the actual historical provider spec through the existing Wire serialization. | Serde JSON and the typed Contract error conversion | Forward the original spec. | agent_sandbox::native::model::tests::legacy_probe_compatibility_continues_to_check_the_provider_fingerprint
pub(crate) fn spec_digest(spec: &serde_json::Value) -> Result<String> {
    crate::sandbox_model::sandbox_spec_digest(spec).map_err(Into::into)
}

pub(crate) use crate::sandbox_model::sandbox_ready as ready;

// formal: blocked — Forward the original Sandbox identity and configured deployment to the Pod ownership check. | Kubernetes Pod and Adapter configuration | Keep namespace, deployment, name and UID in their original positions. | agent_sandbox::native::tests::same_namespace_or_spoofed_labels_do_not_establish_pod_ownership
pub(super) fn owned_pod(pod: &Pod, config: &AgentSandboxConfig, name: &str, uid: &str) -> bool {
    crate::sandbox_model::owned_sandbox_pod(
        pod,
        &config.namespace,
        &config.deployment,
        name,
        uid,
    )
}

#[cfg(test)]
// formal: no decision — Construct the fixed provision request used by native tests.
pub(super) fn direct_native_provision_request() -> crate::RuntimeProvisionRequest {
    crate::RuntimeProvisionRequest::new(
        2,
        crate::SandboxSpec {
            sandbox_id: "sbx_fixture".into(),
            created_by: Some("cma-test".into()),
            runtime_image: Some(super::tests::request().image.uri),
            ..Default::default()
        },
    )
    .with_native_allocation_key("sbx-sbx_fixture".into())
}

#[cfg(test)]
#[path = "model_tests.rs"]
mod tests;
