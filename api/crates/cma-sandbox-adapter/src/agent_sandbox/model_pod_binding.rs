//! Read the Kubernetes evidence required for native runtime Pod binding.

use super::pod_binding_policy::{
    binding_crash_loop, binding_may_try_ready, binding_ready_condition,
    binding_retirement_observation, binding_retirement_phase, binding_routable, binding_running,
    binding_runtime_container, binding_started_container, binding_uids, PodBindingError,
};
use super::pool::NATIVE_HOME_ANNOTATION;
use k8s_openapi::api::core::v1::{ContainerStatus, Pod, PodStatus};
use kube::{api::DynamicObject, ResourceExt};

pub use cma_sandbox_contract::agent_sandbox::model_pod_binding::PodBinding;

type Result<T> = std::result::Result<T, PodBindingError>;

// formal: blocked — Require a live Running Sandbox and pass the original generation and home annotation to the Layer 3 authority check. | Kube DynamicObject and Rust u64 parsing | Parse the generation only after the live Running gate, and forward the stored annotation unchanged. | pod_binding_requires_stored_resume_authority
pub fn is_resumed_native_vct_running(
    object: &DynamicObject,
    validates_resume: impl FnOnce(&str, u64) -> bool,
) -> bool {
    if !binding_running(
        object.metadata.deletion_timestamp.is_some(),
        object
            .data
            .pointer("/spec/operatingMode")
            .and_then(serde_json::Value::as_str),
    ) {
        return false;
    }
    let Some(generation) = object
        .annotations()
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return false;
    };
    match object.annotations().get(NATIVE_HOME_ANNOTATION) {
        Some(encoded) => validates_resume(encoded, generation),
        None => false,
    }
}

// formal: blocked — Parse the observed Pod IP before vetting the standard-library address classifications. | Rust IpAddr | Apply binding_routable to exactly the parsed loopback, unspecified, multicast and link-local flags. | pod_binding_checks_readiness_identity_and_address
fn routable_pod_ip(status: &PodStatus) -> Result<std::net::IpAddr> {
    let ip: std::net::IpAddr = status
        .pod_ip
        .as_ref()
        .and_then(|ip| ip.parse().ok())
        .ok_or_else(|| PodBindingError::Unavailable("Pod has no valid IP"))?;
    let link_local = match ip {
        std::net::IpAddr::V4(address) => address.is_link_local(),
        std::net::IpAddr::V6(address) => address.is_unicast_link_local(),
    };
    if !binding_routable(
        ip.is_loopback(),
        ip.is_unspecified(),
        ip.is_multicast(),
        link_local,
    ) {
        return Err(PodBindingError::Rejected("Pod address is not routable"));
    }
    Ok(ip)
}

// formal: blocked — Pass both raw UIDs before building the old binding fields. | kube ResourceExt and Rust u64 parsing | Preserve exact UID, name, incarnation and generation projections. | pod_binding_checks_readiness_identity_and_address
fn build_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
    ip: std::net::IpAddr,
    container: Option<&ContainerStatus>,
) -> Result<PodBinding> {
    let (sandbox_uid, pod_uid) =
        binding_uids(object.metadata.uid.as_deref(), pod.metadata.uid.as_deref())?;
    Ok(PodBinding {
        sandbox_name: object.name_any(),
        sandbox_uid: sandbox_uid.to_owned(),
        pod_name: pod.name_any(),
        pod_uid: pod_uid.to_owned(),
        pod_ip: ip,
        runtime_generation: object
            .annotations()
            .get("cma/runtime-generation")
            .and_then(|value| value.parse().ok()),
        runtime_container_id: container.and_then(|container| container.container_id.clone()),
        runtime_restart_count: container.map(|container| container.restart_count),
    })
}

// formal: blocked — Require Ready on the live Running Pod and retain the first running runtime entry. | Kubernetes Pod status and container traversal | Feed the exact phase, readiness condition and actual runtime entry to the binding rules. | pod_binding_checks_readiness_identity_and_address
pub fn pod_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| PodBindingError::Unavailable("Pod status missing"))?;
    if !binding_running(
        pod.metadata.deletion_timestamp.is_some(),
        status.phase.as_deref(),
    ) || !pod_reports_ready(status)
    {
        return Err(PodBindingError::Unavailable("Pod is not ready"));
    }
    let ip = routable_pod_ip(status)?;
    let container = status.container_statuses.as_ref().and_then(|containers| {
        containers.iter().find(|container| {
            binding_runtime_container(
                &container.name,
                container
                    .state
                    .as_ref()
                    .is_some_and(|state| state.running.is_some()),
            )
        })
    });
    build_pod_binding(object, pod, ip, container)
}

// formal: blocked — Select any exact Ready=True condition from the observed Pod. | Kubernetes Pod condition traversal | The checked condition receives the original type and status before any condition can mark the Pod Ready. | pod_binding_checks_readiness_identity_and_address
fn pod_reports_ready(status: &PodStatus) -> bool {
    status
        .conditions
        .iter()
        .flatten()
        .any(|condition| binding_ready_condition(&condition.type_, &condition.status))
}

/// Resumed native-VCT Pods can accept assignment as soon as the `runtime` container
/// is Running with a routable IP and container ID, without waiting for kubelet's 1s readinessProbe.
// formal: blocked — Select the first fully started runtime incarnation without requiring kubelet Ready. | Kubernetes Pod status and container traversal | Keep the phase and routable IP checks first and apply binding_started_container to each original entry. | pod_binding_requires_exact_started_incarnation
pub fn pod_started_binding(object: &DynamicObject, pod: &Pod) -> Result<PodBinding> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| PodBindingError::Unavailable("Pod status missing"))?;
    if !binding_running(
        pod.metadata.deletion_timestamp.is_some(),
        status.phase.as_deref(),
    ) {
        return Err(PodBindingError::Unavailable("Pod is not started"));
    }
    let ip = routable_pod_ip(status)?;
    let container = status
        .container_statuses
        .as_ref()
        .and_then(|containers| {
            containers.iter().find(|container| {
                let state = container.state.as_ref();
                binding_started_container(
                    &container.name,
                    container.restart_count,
                    container.container_id.as_deref(),
                    state.is_some_and(|state| state.running.is_some()),
                    state.is_some_and(|state| state.waiting.is_some()),
                    state.is_some_and(|state| state.terminated.is_some()),
                )
            })
        })
        .ok_or_else(|| PodBindingError::Unavailable("Pod runtime container is not started"))?;
    build_pod_binding(object, pod, ip, Some(container))
}

// formal: blocked — Use the started-only route for a qualified resumed Sandbox. | Kubernetes DynamicObject and caller-owned resume and Ready evidence | Use the original started binding error in binding_may_try_ready and invoke the existing Ready check only for an unavailable result. | pod_binding_requires_stored_resume_authority
pub fn runtime_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
    validates_resume: impl FnOnce(&str, u64) -> bool,
    ready: impl FnOnce(&DynamicObject) -> bool,
) -> Result<PodBinding> {
    if is_resumed_native_vct_running(object, validates_resume) {
        match pod_started_binding(object, pod) {
            Ok(binding) => Ok(binding),
            Err(error) if binding_may_try_ready(&error) && ready(object) => {
                pod_binding(object, pod)
            }
            Err(error) => Err(error),
        }
    } else {
        pod_binding(object, pod)
    }
}

/// Retirement may observe an owned Pod before it has a reachable endpoint.
// formal: blocked — Observe a retireable Pod only from its live phase, readiness and incarnation evidence. | Kubernetes Pod status and container traversal | Preserve the phase dispositions, original crash-loop guard and separate routable address validation. | retiring_pod_binding_preserves_incomplete_and_terminal_results
pub fn retirement_pod_binding(object: &DynamicObject, pod: &Pod) -> Result<Option<PodBinding>> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| PodBindingError::Unavailable("Pod status missing"))?;
    if !binding_retirement_phase(
        pod.metadata.deletion_timestamp.is_some(),
        status.phase.as_deref(),
    )? {
        return Ok(None);
    }
    let crash_loop = status.container_statuses.iter().flatten().any(|container| {
        let reason = container
            .state
            .as_ref()
            .and_then(|state| state.waiting.as_ref())
            .and_then(|waiting| waiting.reason.as_deref());
        binding_crash_loop(&container.name, reason)
    });
    if !binding_retirement_observation(
        pod_reports_ready(status),
        crash_loop,
        status.pod_ip.as_deref(),
    ) {
        return Ok(None);
    }
    pod_binding(object, pod).map(Some)
}
