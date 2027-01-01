//! Encode native pool definitions and render the original provider resource.

use cma_runtime_wire::{
    home_volume::HomeVolumePolicy, runtime::RuntimeImage, runtime_bootstrap::RUNTIME_BOOTSTRAP_SOCKET,
};
use kube::{api::DynamicObject, ResourceExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{home_volume_identity::project_home_claim_mode, NATIVE_POOL_API_VERSION};

use super::super::pods::name_hash;
use super::management_plan_policy::pool_definition_fits;
use super::management_target_policy::{
    native_claim_fence_annotations, native_template_home, pool_definition_fence, NativeClaimFence,
};
use super::pod_policy::{NativeFsGroupChangePolicy, NativePoolPodPolicy};
use super::OWNER_LABEL;

pub const DIGEST_ANNOTATION: &str = "cma/native-pool-config";
pub const DEFINITION_ANNOTATION: &str = "cma/native-pool-definition";

pub struct NativePoolResource<'a> {
    pub name: &'a str,
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub digest: &'a str,
    pub definition: &'a str,
}

// formal: blocked — Render the original Kubernetes pool definition. | Kubernetes DynamicObject and Serde JSON and decimal formatting | Preserve the original scope labels, digest, retained definition, template name and UID, and the optional operation fence. | pool_management_plan::pool_resource_preserves_original_template_and_fence
pub fn render_native_pool_resource(
    resource: NativePoolResource<'_>,
    template: &DynamicObject,
    replicas: u32,
    op_fence: Option<u64>,
) -> Result<DynamicObject, serde_json::Error> {
    let mut annotations = json!({
        DIGEST_ANNOTATION: resource.digest,
        "cma/pool-template-uid": template.uid(),
        DEFINITION_ANNOTATION: resource.definition,
    });
    if let Some((annotation, fence)) = pool_definition_fence(op_fence) {
        annotations[annotation] = json!(fence.to_string());
    }
    serde_json::from_value(json!({
        "apiVersion": NATIVE_POOL_API_VERSION,
        "kind": "SandboxWarmPool",
        "metadata": {
            "name": resource.name,
            "namespace": resource.namespace,
            "labels": {OWNER_LABEL: resource.deployment},
            "annotations": annotations,
        },
        "spec": {
            "replicas": replicas,
            "sandboxTemplateRef": {"name": template.name_any()},
            "updateStrategy": {"type": "OnReplenish"},
        },
    }))
}

pub struct NativeClaimResource<'a> {
    pub name: &'a str,
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub pool_name: &'a str,
    pub request_digest: &'a str,
    pub request: &'a str,
}

// formal: blocked — Render the provider SandboxClaim from the original admitted request and optional fence. | Kubernetes DynamicObject and Serde JSON and decimal formatting | Keep the exact name, scope, warm pool reference, request digest and JSON. Write only the checked optional fence annotations. | pool_management_plan::native_claim_resource_keeps_request_and_original_fence
pub fn render_native_claim_resource(
    resource: NativeClaimResource<'_>,
    fence: Option<NativeClaimFence<'_>>,
) -> Result<DynamicObject, serde_json::Error> {
    let mut annotations = json!({
        DIGEST_ANNOTATION: resource.request_digest,
        "cma/pool-claim-request": resource.request,
    });
    if let Some(fields) = native_claim_fence_annotations(fence) {
        annotations[fields.op_id.0] = json!(fields.op_id.1);
        annotations[fields.op_fence.0] = json!(fields.op_fence.1.to_string());
        annotations[fields.claim_key.0] = json!(fields.claim_key.1);
    }
    serde_json::from_value(json!({
        "apiVersion": NATIVE_POOL_API_VERSION,
        "kind": "SandboxClaim",
        "metadata": {
            "name": resource.name,
            "namespace": resource.namespace,
            "labels": {OWNER_LABEL: resource.deployment},
            "annotations": annotations,
        },
        // Claim-level environment or VCTs bypass upstream warm allocation.
        "spec": {"warmPoolRef": {"name": resource.pool_name}},
    }))
}

/// Pod label selecting the deployment-scoped static NetworkPolicy.
pub const STATIC_NETPOL_LABEL: &str = "cma.io/netpol-profile";

pub struct NativeTemplateResource<'a> {
    pub name: &'a str,
    pub namespace: &'a str,
    pub deployment: &'a str,
    pub digest: &'a str,
    pub digest_label: &'a str,
    pub home: &'a HomeVolumePolicy,
    pub image: &'a RuntimeImage,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub service_account: &'a str,
    pub image_pull_secrets: &'a [String],
    pub runtime_class: Option<&'a str>,
    pub fs_group_change_policy: Option<NativeFsGroupChangePolicy>,
}

/// Network fields of the template after qualifying the original typed policy.
pub enum NativeTemplateNetwork<'a, Policy> {
    Static(Option<String>),
    Managed(&'a Policy),
    Default,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeTemplateRenderError {
    NetworkPolicy,
    Resource,
}

// formal: blocked — Render the provider SandboxTemplate with the admitted identity, policy and Home layout. | Kubernetes DynamicObject and Serde JSON and typed policy serialization | Project the original fields, forward the checked Home and network choices, and preserve the original serialization and decode errors. | pool_management_plan::native_template_preserves_original_home_and_pod_fields
pub fn render_native_template_resource(
    resource: NativeTemplateResource<'_>,
    network: NativeTemplateNetwork<'_, impl Serialize>,
) -> Result<DynamicObject, NativeTemplateRenderError> {
    let home = native_template_home(
        project_home_claim_mode(resource.home.mode),
        resource.cpu_millis,
        resource.memory_mib,
    );
    let labels = json!({OWNER_LABEL: resource.deployment, "cma/pool-config": resource.digest_label});
    let mounts: Vec<_> = [
        (home.mount_path, "home"),
        ("/var/lib/cma-runtime", "state"),
        ("/var/lib/cma-transfer", "transfer"),
    ]
    .into_iter()
    .map(|(path, sub)| json!({"name":"home","mountPath":path,"subPath":sub,"readOnly":false}))
    .collect();
    let pulls: Vec<_> = resource
        .image_pull_secrets
        .iter()
        .map(|name| json!({"name":name}))
        .collect();
    let resources =
        json!({"cpu":format!("{}m",resource.cpu_millis),"memory":format!("{}Mi",resource.memory_mib)});
    let mut pod = json!({
        "metadata":{"labels":labels},"spec":{
            "automountServiceAccountToken":false,"serviceAccountName":resource.service_account,
            "restartPolicy":"Always","imagePullSecrets":pulls,
            "hostNetwork":false,"hostPID":false,"hostIPC":false,"shareProcessNamespace":false,
            "initContainers":[],"ephemeralContainers":[],
            "securityContext":{"runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,"fsGroup":10001},
            "containers":[{"name":"runtime","image":resource.image.uri,
                "command":["/usr/local/bin/layer4-runtime","--wait-for-assignment"],"args":[],
                "env":[{"name":"CHRONO_RUNTIME_POD_UID","valueFrom":{"fieldRef":{"apiVersion":"v1","fieldPath":"metadata.uid"}}}],
                "envFrom":[],"resources":{"requests":resources,"limits":resources},
                "ports":[{"name":"control","containerPort":9090}],
                "readinessProbe":{"exec":{"command":["/usr/bin/test","-S",RUNTIME_BOOTSTRAP_SOCKET]},"periodSeconds":1,"timeoutSeconds":5},
                "securityContext":{"allowPrivilegeEscalation":false,"privileged":false,
                    "runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,
                    "seccompProfile":{"type":"RuntimeDefault"},"capabilities":{"drop":["ALL"],"add":[]}},
                "volumeDevices":[],
                "volumeMounts":mounts}]
        }
    });
    if let Some(class) = &resource.runtime_class {
        pod["spec"]["runtimeClassName"] = json!(class);
    }
    if let Some(policy) = resource.fs_group_change_policy {
        pod["spec"]["securityContext"]["fsGroupChangePolicy"] = json!(policy);
    }
    let mut template = json!({"apiVersion":NATIVE_POOL_API_VERSION,"kind":"SandboxTemplate",
        "metadata":{"name":resource.name,"namespace":resource.namespace,"labels":labels,
            "annotations":{DIGEST_ANNOTATION:resource.digest}},
        "spec":{"service":false,"podTemplate":pod,"volumeClaimTemplatesPolicy":"Disallowed",
            "volumeClaimTemplates":[{"metadata":{"name":"home","labels":{"cma/pool-config":resource.digest_label},
                "annotations":{"cma/pool-seed-uid":resource.home.template_generation}},
                "spec":{"accessModes":["ReadWriteOncePod"],"volumeMode":"Filesystem",
                    "storageClassName":resource.home.storage_class,
                    "resources":{"requests":{"storage":format!("{}Gi",resource.home.capacity_gib)}},
                    "dataSource":{"apiGroup":"snapshot.storage.k8s.io","kind":"VolumeSnapshot","name":resource.home.template_name}}}]}});
    if let Some(initializer) = home.initializer {
        template["spec"]["volumeClaimTemplates"][0]["spec"]
            .as_object_mut()
            .unwrap()
            .remove("dataSource");
        template["spec"]["volumeClaimTemplates"][0]["metadata"]["annotations"] =
            json!({"cma/home-layout":initializer.layout});
        template["spec"]["podTemplate"]["spec"]["initContainers"] = json!([{
            "name":"initialize-home","image":resource.image.uri,
            "command":["/usr/local/bin/layer4-runtime",initializer.command,"/mnt/cma-home"],
            "args":[],"env":[],"envFrom":[],
            "securityContext":{"allowPrivilegeEscalation":false,"privileged":false,
                "runAsNonRoot":true,"runAsUser":10001,"runAsGroup":10001,
                "seccompProfile":{"type":"RuntimeDefault"},"capabilities":{"drop":["ALL"]}},
            "resources":{"requests":{"cpu":"10m","memory":"16Mi"},
                "limits":{"cpu":format!("{}m",initializer.cpu_millis),"memory":format!("{}Mi",initializer.memory_mib)}},
            "volumeMounts":[{"name":"home","mountPath":"/mnt/cma-home","readOnly":false}]
        }]);
    }
    match network {
        NativeTemplateNetwork::Static(profile) => {
            template["spec"]["networkPolicyManagement"] = json!("Unmanaged");
            if let Some(profile) = profile {
                template["spec"]["podTemplate"]["metadata"]["labels"][STATIC_NETPOL_LABEL] =
                    json!(profile);
            }
        }
        NativeTemplateNetwork::Managed(policy) => {
            template["spec"]["networkPolicyManagement"] = json!("Managed");
            template["spec"]["networkPolicy"] = serde_json::to_value(policy)
                .map_err(|_| NativeTemplateRenderError::NetworkPolicy)?;
        }
        NativeTemplateNetwork::Default => {}
    }
    serde_json::from_value(template).map_err(|_| NativeTemplateRenderError::Resource)
}

// formal: blocked — Project a template to its original core Sandbox spec. | Serde JSON field projection and Kubernetes controller label formatting | Drop the three template-only fields, preserve other fields, and use only the qualified original template name for an additional legacy network policy selector. | pool_management_plan::sandbox_projection_keeps_only_the_requested_controller_label
pub fn project_native_sandbox_spec(
    template: &DynamicObject,
    selector_template_name: Option<&str>,
) -> Value {
    let mut spec = template.data["spec"].clone();
    for field in [
        "volumeClaimTemplatesPolicy",
        "networkPolicyManagement",
        "networkPolicy",
    ] {
        spec.as_object_mut().unwrap().remove(field);
    }
    if let Some(name) = selector_template_name {
        spec["podTemplate"]["metadata"]["labels"]["agents.x-k8s.io/sandbox-template-ref-hash"] =
            json!(name_hash(name));
    }
    spec
}

#[derive(Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(deserialize = "Spec: Deserialize<'de>, Network: Deserialize<'de>")
)]
pub struct NativePoolDefinition<Spec, Network> {
    pub spec: Spec,
    pub pod_policy: NativePoolPodPolicy<Network>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PoolDefinitionError {
    MissingOrOversized,
    Malformed,
}

// formal: blocked — Write the original pool definition JSON fields in order. | Serde JSON serialization | Preserve the spec and Pod policy names and optional-field encoding. | pool_management_plan::pool_definition_preserves_wire_bytes_and_read_bound
pub fn encode_pool_definition(
    spec: &impl Serialize,
    pod_policy: NativePoolPodPolicy<impl Serialize>,
) -> Result<String, serde_json::Error> {
    serde_json::to_string(&NativePoolDefinition { spec, pod_policy })
}

// formal: blocked — Decode only an original bounded annotation. | Serde JSON deserialization | Apply the byte bound before parsing and distinguish a missing annotation from malformed JSON. | pool_management_plan::pool_definition_preserves_wire_bytes_and_read_bound
pub fn decode_pool_definition<Spec: DeserializeOwned, Network: DeserializeOwned>(
    encoded: Option<&str>,
) -> Result<NativePoolDefinition<Spec, Network>, PoolDefinitionError> {
    let encoded = encoded
        .filter(|value| pool_definition_fits(value.len()))
        .ok_or(PoolDefinitionError::MissingOrOversized)?;
    serde_json::from_str(encoded).map_err(|_| PoolDefinitionError::Malformed)
}
