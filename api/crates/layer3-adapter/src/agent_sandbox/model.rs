use super::{rejected, OWNER_LABEL, RUNTIME_LABEL, SPEC_ANNOTATION};
use crate::{provider::ProviderSandboxRequest, Result, RuntimeHandle};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::json;
use std::collections::BTreeMap;

pub use cma_sandbox_adapter::model_pod_binding::PodBinding;
use cma_sandbox_adapter::{model_pod_binding, pod_binding_policy::PodBindingError};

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

fn binding_error(error: PodBindingError) -> crate::AdapterError {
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

impl ProviderSandboxRequest {
    /// Control-plane lookup key for native allocations, supplied by the caller.
    pub const NATIVE_ALLOCATION_KEY: &'static str = "cma/runtime-allocation-key";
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
        &crate::provider_request_digest(&identity)?[..56]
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
    if !crate::provider_finality::digest(digest) {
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
        crate::provider_request_digest(&spec)?,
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

pub(crate) fn spec_digest(spec: &serde_json::Value) -> Result<String> {
    let mut canonical = spec.clone();
    if let Some(object) = canonical.as_object_mut() {
        object.remove("shutdownTime");
        object.remove("shutdownPolicy");
    }
    canonical["operatingMode"] = json!("Running");
    crate::provider_request_digest(&canonical)
}

pub(super) fn spec_annotation_matches(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<bool> {
    let actual_digest = actual.annotations().get(SPEC_ANNOTATION);
    if actual_digest == desired.annotations().get(SPEC_ANNOTATION) {
        return Ok(true);
    }
    let legacy_period = actual
        .data
        .pointer("/spec/podTemplate/spec/containers/0/readinessProbe/periodSeconds")
        .and_then(serde_json::Value::as_u64)
        == Some(2)
        && desired
            .data
            .pointer("/spec/podTemplate/spec/containers/0/readinessProbe/periodSeconds")
            .and_then(serde_json::Value::as_u64)
            == Some(1);
    let legacy_timeout = actual
        .data
        .pointer("/spec/podTemplate/spec/containers/0/readinessProbe/timeoutSeconds")
        .is_none()
        && desired
            .data
            .pointer("/spec/podTemplate/spec/containers/0/readinessProbe/timeoutSeconds")
            .and_then(serde_json::Value::as_u64)
            == Some(5);
    if !legacy_period && !legacy_timeout {
        return Ok(false);
    }
    let mut legacy = desired.data["spec"].clone();
    if let Some(probe) = legacy.pointer_mut("/podTemplate/spec/containers/0/readinessProbe") {
        if legacy_period {
            probe["periodSeconds"] = json!(2);
        }
        if legacy_timeout {
            if let Some(map) = probe.as_object_mut() {
                map.shift_remove("timeoutSeconds");
            }
        }
    }
    let expected = spec_digest(&legacy)?;
    Ok(actual_digest == Some(&expected))
}

pub(crate) fn ready(object: &DynamicObject) -> bool {
    let generation = object.metadata.generation.unwrap_or(0);
    object
        .data
        .pointer("/status/conditions")
        .and_then(|v| v.as_array())
        .is_some_and(|rows| {
            rows.iter().any(|c| {
                c["type"] == "Ready"
                    && c["status"] == "True"
                    && generation > 0
                    && c["observedGeneration"].as_i64() == Some(generation)
            })
        })
}

pub(super) fn owned_pod(pod: &Pod, config: &AgentSandboxConfig, name: &str, uid: &str) -> bool {
    pod.namespace().as_deref() == Some(&config.namespace)
        && pod.labels().get(OWNER_LABEL) == Some(&config.deployment)
        && pod.labels().get(super::pods::TRACKING_LABEL) == Some(&super::pods::name_hash(name))
        && pod
            .metadata
            .owner_references
            .as_ref()
            .is_some_and(|owners| {
                owners.iter().any(|o| {
                    o.api_version == "agents.x-k8s.io/v1beta1"
                        && o.kind == "Sandbox"
                        && o.name == name
                        && o.uid == uid
                        && o.controller == Some(true)
                })
            })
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
