//! Read and compare native Sandbox provider objects.

use cma_runtime_wire::{
    provider_finality::provider_request_digest, runtime_failure::WireValueError,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};
use serde_json::{json, Value};

use super::{
    pods::{name_hash, TRACKING_LABEL},
    pool::OWNER_LABEL,
    sandbox_model_policy::{
        legacy_sandbox_probe_fields, sandbox_conditions_ready, sandbox_pod_owner_matches,
        sandbox_spec_digest_matches,
    },
};

pub const SPEC_ANNOTATION: &str = "cma/agent-sandbox-spec";
const SPEC_PROBE_PATH: &str = "/podTemplate/spec/containers/0/readinessProbe";

// formal: blocked — Canonicalize the original provider spec for its annotation. | Serde JSON and the Wire fingerprint | Exclude the mutable shutdown fields and use the canonical Running mode. | native_sandbox_model::native_sandbox_probe_compatibility_requires_the_exact_recreated_spec
pub fn sandbox_spec_digest(spec: &Value) -> Result<String, WireValueError> {
    let mut canonical = spec.clone();
    if let Some(object) = canonical.as_object_mut() {
        object.remove("shutdownTime");
        object.remove("shutdownPolicy");
    }
    canonical["operatingMode"] = json!("Running");
    provider_request_digest(&canonical)
}

// formal: blocked — Compare the original annotations and recreate only the supported historical probe fields. | Kubernetes annotations, Serde JSON and the Wire fingerprint | A present null timeout is distinct from an omitted timeout. Every other field remains in the recomputed fingerprint. | native_sandbox_model::native_sandbox_probe_compatibility_requires_the_exact_recreated_spec
pub fn sandbox_spec_annotation_matches(
    actual: &DynamicObject,
    desired: &DynamicObject,
) -> Result<bool, WireValueError> {
    let actual_digest = actual
        .annotations()
        .get(SPEC_ANNOTATION)
        .map(String::as_str);
    let desired_digest = desired
        .annotations()
        .get(SPEC_ANNOTATION)
        .map(String::as_str);
    if sandbox_spec_digest_matches(actual_digest, desired_digest) {
        return Ok(true);
    }

    let actual_probe = actual.data["spec"].pointer(SPEC_PROBE_PATH);
    let desired_probe = desired.data["spec"].pointer(SPEC_PROBE_PATH);
    let fields = legacy_sandbox_probe_fields(
        actual_probe
            .and_then(|probe| probe.get("periodSeconds"))
            .and_then(Value::as_u64),
        desired_probe
            .and_then(|probe| probe.get("periodSeconds"))
            .and_then(Value::as_u64),
        actual_probe
            .and_then(|probe| probe.get("timeoutSeconds"))
            .is_some(),
        desired_probe
            .and_then(|probe| probe.get("timeoutSeconds"))
            .and_then(Value::as_u64),
    );
    let Some((period, timeout)) = fields else {
        return Ok(false);
    };

    let mut legacy = desired.data["spec"].clone();
    if let Some(probe) = legacy.pointer_mut(SPEC_PROBE_PATH) {
        if period {
            probe["periodSeconds"] = json!(2);
        }
        if timeout {
            if let Some(object) = probe.as_object_mut() {
                object.shift_remove("timeoutSeconds");
            }
        }
    }
    let expected = sandbox_spec_digest(&legacy)?;
    Ok(sandbox_spec_digest_matches(actual_digest, Some(&expected)))
}

// formal: blocked — Use the actual Sandbox generation and every provider condition. | Kubernetes DynamicObject and Serde JSON | Preserve the raw condition strings and optional observed generation before deciding readiness. | native_sandbox_model::sandbox_ready_requires_a_current_ready_condition
pub fn sandbox_ready(object: &DynamicObject) -> bool {
    let generation = object.metadata.generation.unwrap_or(0);
    let Some(conditions) = object
        .data
        .pointer("/status/conditions")
        .and_then(Value::as_array)
    else {
        return false;
    };
    let conditions: Vec<_> = conditions
        .iter()
        .map(|condition| {
            (
                condition["type"].as_str(),
                condition["status"].as_str(),
                condition["observedGeneration"].as_i64(),
            )
        })
        .collect();
    sandbox_conditions_ready(generation, &conditions)
}

// formal: blocked — Require the current Sandbox's exact controller reference on the observed Pod. | Kubernetes Pod metadata and pinned tracking label | Pass the original namespace, deployment, tracking label and every owner reference to the ownership rule. | native_sandbox_model::sandbox_ownership_checks_the_full_controller_reference
pub fn owned_sandbox_pod(
    pod: &Pod,
    namespace: &str,
    deployment: &str,
    name: &str,
    uid: &str,
) -> bool {
    let expected_tracking = name_hash(name);
    let owners: Vec<_> = pod
        .metadata
        .owner_references
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|owner| {
            (
                owner.api_version.as_str(),
                owner.kind.as_str(),
                owner.name.as_str(),
                owner.uid.as_str(),
                owner.controller,
            )
        })
        .collect();
    sandbox_pod_owner_matches(
        (namespace, deployment, expected_tracking.as_str(), name, uid),
        (
            pod.metadata.namespace.as_deref(),
            pod.labels().get(OWNER_LABEL).map(String::as_str),
            pod.labels().get(TRACKING_LABEL).map(String::as_str),
        ),
        &owners,
    )
}
