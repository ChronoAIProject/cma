//! Strict target-specific startup exit detection for retained runtime image updates.
//!
//! Only an exact, qualified nonzero exit of the admitted successor's `"runtime"`
//! container fails the update immediately. Missing, ambiguous, stale, or ordinary
//! Pending evidence remains retryable within the operation deadline.
use cma_sandbox_contract::error::RuntimeTargetStartupExit;
use k8s_openapi::api::core::v1::{ContainerStateTerminated, ContainerStatus, Pod};
use kube::{api::DynamicObject, ResourceExt};

use super::target_startup_policy::{
    startup_exit_container, startup_expectation_present, startup_image_id_matches,
    startup_live_pod_uid, startup_revision_matches, startup_runtime_index, startup_runtime_unready,
    startup_spec_image_matches, startup_subject_matches, startup_template_has_runtime_image,
    startup_termination_source, TerminationSource,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetStartupExpectation {
    pub sandbox_uid: String,
    pub generation: u64,
    pub target_image: String,
}

// formal: core — Project the Sandbox and Pod fields and build the receipt from the checked exit evidence. | agent_sandbox::target_startup_policy::startup_exit_container
pub fn nonzero_startup_exit(
    object: &DynamicObject,
    pod: &Pod,
    expected: &TargetStartupExpectation,
) -> Option<RuntimeTargetStartupExit> {
    if !startup_expectation_present(&expected.sandbox_uid, expected.generation) {
        return None;
    }
    if !startup_subject_matches(
        object.metadata.deletion_timestamp.is_some(),
        object.metadata.uid.as_deref(),
        object
            .data
            .pointer("/spec/operatingMode")
            .and_then(serde_json::Value::as_str),
        &expected.sandbox_uid,
    ) {
        return None;
    }
    let observed_generation = object
        .annotations()
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())?;
    let expected_image_sha = image_sha256(&expected.target_image);
    if !startup_revision_matches(
        observed_generation,
        expected.generation,
        object
            .annotations()
            .get("cma/image-sha256")
            .map(String::as_str),
        &expected_image_sha,
    ) || !sandbox_template_runtime_image_matches(object, &expected.target_image)
    {
        return None;
    }
    let pod_uid = startup_live_pod_uid(
        pod.metadata.deletion_timestamp.is_some(),
        pod.metadata.uid.as_deref(),
    )?;
    let runtime = runtime_for_image(pod, &expected.target_image)?;
    if !startup_runtime_unready(runtime.ready) {
        return None;
    }
    let terminated = terminated_runtime_instance(runtime)?;
    let container_id = startup_exit_container(
        terminated.container_id.as_deref(),
        terminated.exit_code,
        terminated.finished_at.is_some(),
    )?;
    Some(RuntimeTargetStartupExit {
        sandbox_uid: expected.sandbox_uid.clone(),
        pod_uid: pod_uid.to_owned(),
        generation: expected.generation,
        target_image: expected.target_image.clone(),
        container_id: container_id.to_owned(),
        exit_code: terminated.exit_code,
        reason: terminated.reason.clone(),
    })
}

// formal: core — Select the first Kubernetes runtime entry in each list and check its observed images. | agent_sandbox::target_startup_policy::startup_image_id_matches
pub fn runtime_for_image<'a>(pod: &'a Pod, image: &str) -> Option<&'a ContainerStatus> {
    let containers = &pod.spec.as_ref()?.containers;
    let names: Vec<_> = containers
        .iter()
        .map(|container| container.name.as_str())
        .collect();
    let spec_runtime_image = containers[startup_runtime_index(&names)?]
        .image
        .as_deref()?;
    if !startup_spec_image_matches(spec_runtime_image, image) {
        return None;
    }
    let statuses = pod.status.as_ref()?.container_statuses.as_ref()?;
    let names: Vec<_> = statuses.iter().map(|status| status.name.as_str()).collect();
    let runtime = &statuses[startup_runtime_index(&names)?];
    startup_image_id_matches(runtime.image_id.as_bytes(), image.as_bytes()).then_some(runtime)
}

// formal: no decision — Render the original image URI hash as unpadded URL-safe Base64.
pub fn image_sha256(uri: &str) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    use sha2::{Digest, Sha256};

    URL_SAFE_NO_PAD.encode(Sha256::digest(uri.as_bytes()))
}

// formal: core — Project every Kubernetes JSON container record for the checked template search. | agent_sandbox::target_startup_policy::startup_template_has_runtime_image
fn sandbox_template_runtime_image_matches(object: &DynamicObject, target_image: &str) -> bool {
    let observed: Vec<_> = object
        .data
        .pointer("/spec/podTemplate/spec/containers")
        .and_then(|containers| containers.as_array())
        .into_iter()
        .flatten()
        .map(|container| {
            (
                container.get("name").and_then(serde_json::Value::as_str),
                container.get("image").and_then(serde_json::Value::as_str),
            )
        })
        .collect();
    startup_template_has_runtime_image(&observed, target_image)
}

// formal: core — Apply checked termination precedence to the current and last Kubernetes states. | agent_sandbox::target_startup_policy::startup_termination_source
fn terminated_runtime_instance(runtime: &ContainerStatus) -> Option<&ContainerStateTerminated> {
    let current = runtime
        .state
        .as_ref()
        .and_then(|state| state.terminated.as_ref());
    match startup_termination_source(
        runtime.container_id.as_deref(),
        current.map(|terminated| terminated.container_id.as_deref()),
    ) {
        TerminationSource::Current => current,
        TerminationSource::Prior => runtime
            .last_state
            .as_ref()
            .and_then(|state| state.terminated.as_ref()),
        TerminationSource::Refuse => None,
    }
}

#[cfg(test)]
#[path = "target_startup_tests.rs"]
mod tests;
