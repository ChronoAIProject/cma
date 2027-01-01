//! Encode native pool definitions and render the original provider resource.

use kube::{api::DynamicObject, ResourceExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::NATIVE_POOL_API_VERSION;

use super::super::pods::name_hash;
use super::management_plan_policy::pool_definition_fits;
use super::management_target_policy::pool_definition_fence;
use super::pod_policy::NativePoolPodPolicy;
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
