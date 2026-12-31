//! Fresh evidence from the exact owned Kubernetes runtime container.

use cma_runtime_wire::runtime_status::RuntimeStatusRequest;
use cma_sandbox_contract::runtime_startup_policy::{
    running_image_matches, RetainedStartupPolicyReadback,
};
use k8s_openapi::api::core::v1::Pod;
use kube::{api::DynamicObject, ResourceExt};

use super::{
    model_pod_binding::PodBinding,
    receiver_incarnation_policy::{
        receiver_expected_container, receiver_generation_matches, receiver_pod_layout,
        receiver_positive_generation, receiver_status_container,
    },
};

#[derive(Clone, PartialEq, Eq)]
pub struct ReceiverIncarnation {
    pub image_id: String,
    started_at: String,
    runtime_generation: Option<u64>,
    sandbox_generation: Option<i64>,
    pub runtime_contract: Option<String>,
}

impl ReceiverIncarnation {
    // formal: blocked — Require the original runtime generation before qualifying the running image. | Sandbox Contract running image comparison | Pass the retained manifest and config image values unchanged, and do not use an absent generation. | receiver_incarnation::retained_startup_policy_checks_generation_and_image
    pub fn matches_retained_startup_policy(
        &self,
        readback: &RetainedStartupPolicyReadback<'_, RuntimeStatusRequest>,
    ) -> bool {
        receiver_generation_matches(self.runtime_generation, readback.runtime.generation)
            && running_image_matches(&self.image_id, readback.image, readback.config_digest)
    }
}

// formal: blocked — Bind the actual Kubernetes Pod and Sandbox observations to one receiver. | Kubernetes Pod and Resource metadata, Rust u64 parsing | Compare the original binding first, enforce the container layout and retain the exact image, start time, generations and runtime contract. | receiver_incarnation::only_the_exact_owned_runtime_can_supply_a_receiver
pub fn observe_receiver_incarnation(
    sandbox: &DynamicObject,
    pod: &Pod,
    current: &PodBinding,
    expected: &PodBinding,
) -> Result<ReceiverIncarnation, &'static str> {
    if current != expected {
        return Err("runtime receiver incarnation changed");
    }
    let invalid = "runtime receiver incarnation is incomplete";
    let container_id = receiver_expected_container(
        expected.runtime_container_id.as_deref(),
        expected.runtime_restart_count,
    )
    .ok_or(invalid)?;
    let spec = pod.spec.as_ref().ok_or(invalid)?;
    let status = pod.status.as_ref().ok_or(invalid)?;
    let ordinary_name = match spec.containers.as_slice() {
        [runtime] => Some(runtime.name.as_str()),
        _ => None,
    };
    if !receiver_pod_layout(
        spec.host_network,
        ordinary_name,
        spec.ephemeral_containers
            .as_ref()
            .is_some_and(|items| !items.is_empty()),
        status
            .ephemeral_container_statuses
            .as_ref()
            .is_some_and(|items| !items.is_empty()),
        spec.init_containers
            .iter()
            .flatten()
            .any(|init| init.restart_policy.as_deref() == Some("Always")),
    ) {
        return Err(invalid);
    }
    let Some([container]) = status.container_statuses.as_deref() else {
        return Err(invalid);
    };
    if !receiver_status_container(
        &container.name,
        container.ready,
        container.container_id.as_deref(),
        container_id,
        &container.image_id,
    ) {
        return Err(invalid);
    }
    let started_at = container
        .state
        .as_ref()
        .and_then(|state| state.running.as_ref())
        .and_then(|state| state.started_at.as_ref())
        .ok_or(invalid)?;
    let runtime_generation = sandbox
        .annotations()
        .get("cma/runtime-generation")
        .map(|value| receiver_positive_generation(value.parse().ok()).ok_or(invalid))
        .transpose()?;
    Ok(ReceiverIncarnation {
        image_id: container.image_id.clone(),
        started_at: started_at.0.to_string(),
        runtime_generation,
        sandbox_generation: sandbox.metadata.generation,
        runtime_contract: sandbox.annotations().get("cma/runtime-contract").cloned(),
    })
}
