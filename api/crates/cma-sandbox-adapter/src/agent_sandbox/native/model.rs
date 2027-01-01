use super::{rejected, OWNER_LABEL, RUNTIME_LABEL, SPEC_ANNOTATION};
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

fn validates_resume(encoded: &str, generation: u64) -> bool {
    serde_json::from_str::<super::NativePoolHomeOrigin>(encoded)
        .is_ok_and(|origin| super::pool::is_resumed_native_vct_generation(&origin, generation))
}

pub(super) fn is_resumed_native_vct_running(object: &DynamicObject) -> bool {
    model_pod_binding::is_resumed_native_vct_running(object, validates_resume)
}

pub(super) fn pod_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::pod_binding(object, pod).map_err(binding_error)
}

#[cfg(test)]
pub(super) fn pod_started_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::pod_started_binding(object, pod).map_err(binding_error)
}

pub(super) fn runtime_pod_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    model_pod_binding::runtime_pod_binding(object, pod, validates_resume, ready)
        .map_err(binding_error)
}

pub(super) fn retirement_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<Option<PodBinding>> {
    model_pod_binding::retirement_pod_binding(object, pod).map_err(binding_error)
}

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
    pub fn validate(&self) -> Result<()> {
        if let Some(policy) = &self.template_network_policy {
            policy.validate()?;
        }
        if !dns_label(&self.namespace)
            || !label_value(&self.deployment)
            || !dns_label(&self.service_account)
            || self.runtime_class.as_ref().is_some_and(|s| !dns_label(s))
            || self.image_pull_secrets.iter().any(|s| !dns_label(s))
            || self.control_key.len() < 32
            || self.control_key.len() > 8192
        {
            return Err(rejected("invalid agent-sandbox deployment configuration"));
        }
        Ok(())
    }
}

pub(super) use cma_runtime_wire::agent_sandbox::model::dns_label;

fn label_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.as_bytes()[value.len() - 1].is_ascii_alphanumeric()
}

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
pub fn native_member_identity(handle: &RuntimeHandle) -> Result<Option<(&str, &str)>> {
    if handle.0.starts_with("agent-sandbox:") {
        parse_handle(handle).map(Some)
    } else {
        Ok(None)
    }
}

pub(crate) fn parse_handle(value: &RuntimeHandle) -> Result<(&str, &str)> {
    let (name, uid) = value
        .0
        .strip_prefix("agent-sandbox:")
        .and_then(|s| s.split_once(':'))
        .ok_or_else(|| rejected("invalid agent-sandbox runtime handle"))?;
    if !dns_label(name) || !dns_label(uid) {
        return Err(rejected("invalid Sandbox name or UID"));
    }
    Ok((name, uid))
}

/// Decode the logical key to the Sandbox ID used by the provider name hash.
/// Keeping the same provider projection also finds historical allocations.
pub(super) fn allocation_sandbox_id<'a>(key: &'a str, sandbox_id: &str) -> Result<&'a str> {
    key.strip_prefix("sbx-")
        .filter(|id| !id.is_empty() && *id == sandbox_id)
        .ok_or_else(|| rejected("native allocation key belongs to another Sandbox"))
}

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
pub(super) fn desired(
    config: &AgentSandboxConfig,
    request: &ProviderSandboxRequest,
    control_token: &str,
) -> Result<DynamicObject> {
    desired_at(config, request, control_token, &name(request)?)
}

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
    if request.metadata.get(OWNER_LABEL) != Some(&config.deployment)
        || request.entrypoint.is_empty()
        || request.timeout.is_some()
        || request.env.contains_key("CHRONO_RUNTIME_CONTROL_TOKEN")
    {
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

fn resource<'a>(request: &'a ProviderSandboxRequest, key: &str, unit: &str) -> Result<&'a str> {
    let value = request
        .resource_limits
        .get(key)
        .ok_or_else(|| rejected("CPU and memory are required"))?;
    let quantity = value.strip_suffix(unit).and_then(|s| s.parse::<u64>().ok());
    if quantity.is_none_or(|n| n == 0 || n > 1_048_576) {
        return Err(rejected("invalid resource size"));
    }
    Ok(value)
}

// formal: blocked — Compare the original provider spec annotations using the same legacy probe compatibility. | Kubernetes objects and the typed Layer 3 error conversion | Forward the original actual and desired objects. | agent_sandbox::model::tests::legacy_probe_compatibility_continues_to_check_the_provider_fingerprint
pub(super) fn spec_annotation_matches(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<bool> {
    crate::sandbox_model::sandbox_spec_annotation_matches(actual, desired)
        .map_err(Into::into)
}

// formal: blocked — Fingerprint the actual historical provider spec through the existing Wire serialization. | Serde JSON and the typed Layer 3 error conversion | Forward the original spec. | agent_sandbox::model::tests::legacy_probe_compatibility_continues_to_check_the_provider_fingerprint
pub(crate) fn spec_digest(spec: &serde_json::Value) -> Result<String> {
    crate::sandbox_model::sandbox_spec_digest(spec).map_err(Into::into)
}

pub(crate) use crate::sandbox_model::sandbox_ready as ready;

// formal: blocked — Forward the original Sandbox identity and configured deployment to the Pod ownership check. | Kubernetes Pod and Layer 3 configuration | Keep namespace, deployment, name and UID in their original positions. | agent_sandbox::pool::claim_guard_tests::create_binding_checks_the_same_owned_pod_before_assignment_delivery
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
