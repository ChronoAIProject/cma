//! Strict target-specific startup exit detection for retained runtime image updates.
//!
//! Only an exact, qualified nonzero exit of the admitted successor's `"runtime"`
//! container fails the update immediately. Missing, ambiguous, stale, or ordinary
//! Pending evidence remains retryable within the operation deadline.
use crate::RuntimeTargetStartupExit;
use k8s_openapi::api::core::v1::{ContainerStateTerminated, ContainerStatus, Pod};
use kube::{api::DynamicObject, ResourceExt};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TargetStartupExpectation {
    pub(crate) sandbox_uid: String,
    pub(crate) generation: u64,
    pub(crate) target_image: String,
}

pub(crate) fn nonzero_startup_exit(
    object: &DynamicObject,
    pod: &Pod,
    expected: &TargetStartupExpectation,
) -> Option<RuntimeTargetStartupExit> {
    if expected.sandbox_uid.is_empty() || expected.generation == 0 {
        return None;
    }
    let target_digest = target_image_digest(&expected.target_image)?;
    if object.metadata.deletion_timestamp.is_some()
        || object.uid().as_deref() != Some(expected.sandbox_uid.as_str())
        || object
            .data
            .pointer("/spec/operatingMode")
            .and_then(|value| value.as_str())
            != Some("Running")
    {
        return None;
    }
    let observed_generation = object
        .annotations()
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())?;
    let expected_image_sha = crate::hosted::image_sha256(&expected.target_image);
    if observed_generation != expected.generation
        || object
            .annotations()
            .get("cma/image-sha256")
            .map(String::as_str)
            != Some(expected_image_sha.as_str())
        || !sandbox_template_runtime_image_matches(object, &expected.target_image)
    {
        return None;
    }
    if pod.metadata.deletion_timestamp.is_some() {
        return None;
    }
    let pod_uid = pod.uid().filter(|uid| !uid.is_empty())?;
    let spec_runtime_image = pod
        .spec
        .as_ref()?
        .containers
        .iter()
        .find(|container| container.name == "runtime")?
        .image
        .as_deref()?;
    if spec_runtime_image != expected.target_image {
        return None;
    }
    let runtime = pod
        .status
        .as_ref()?
        .container_statuses
        .as_ref()?
        .iter()
        .find(|status| status.name == "runtime")?;
    if runtime.ready
        || !image_matches_target(&runtime.image, &expected.target_image, target_digest)
        || !image_matches_target(&runtime.image_id, &expected.target_image, target_digest)
    {
        return None;
    }
    let terminated = terminated_runtime_instance(runtime)?;
    let container_id = terminated
        .container_id
        .as_deref()
        .filter(|id| !id.is_empty())?;
    if terminated.exit_code == 0 || terminated.finished_at.is_none() {
        return None;
    }
    Some(RuntimeTargetStartupExit {
        sandbox_uid: expected.sandbox_uid.clone(),
        pod_uid,
        generation: expected.generation,
        target_image: expected.target_image.clone(),
        container_id: container_id.to_owned(),
        exit_code: terminated.exit_code,
        reason: terminated.reason.clone(),
    })
}

fn target_image_digest(target_image: &str) -> Option<&str> {
    let (_, hex) = target_image.rsplit_once("@sha256:")?;
    if !crate::provider_finality::digest(hex) {
        return None;
    }
    target_image.rsplit_once('@').map(|(_, digest)| digest)
}

fn image_matches_target(observed: &str, target_image: &str, target_digest: &str) -> bool {
    if observed.is_empty() {
        return false;
    }
    let stripped = observed
        .strip_prefix("docker-pullable://")
        .or_else(|| observed.strip_prefix("containerd://"))
        .or_else(|| observed.strip_prefix("docker://"))
        .unwrap_or(observed);
    if stripped == target_image {
        return true;
    }
    stripped
        .rsplit_once('@')
        .map_or(stripped, |(_, digest)| digest)
        == target_digest
}

fn sandbox_template_runtime_image_matches(object: &DynamicObject, target_image: &str) -> bool {
    object
        .data
        .pointer("/spec/podTemplate/spec/containers")
        .and_then(|containers| containers.as_array())
        .is_some_and(|containers| {
            containers.iter().any(|container| {
                container.get("name").and_then(|value| value.as_str()) == Some("runtime")
                    && container.get("image").and_then(|value| value.as_str()) == Some(target_image)
            })
        })
}

fn terminated_runtime_instance(runtime: &ContainerStatus) -> Option<&ContainerStateTerminated> {
    if let Some(terminated) = runtime
        .state
        .as_ref()
        .and_then(|state| state.terminated.as_ref())
    {
        if let Some(current_id) = runtime.container_id.as_deref().filter(|id| !id.is_empty()) {
            if terminated.container_id.as_deref() != Some(current_id) {
                return None;
            }
        }
        return Some(terminated);
    }
    runtime
        .last_state
        .as_ref()
        .and_then(|state| state.terminated.as_ref())
}

#[cfg(test)]
#[path = "target_startup_tests.rs"]
mod tests;
