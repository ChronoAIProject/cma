use super::super::{pool, rejected, unavailable, NativePoolHomeOrigin, NATIVE_HOME_ANNOTATION};
use super::ready;
use crate::{AdapterError, Result};
use k8s_openapi::api::core::v1::{ContainerStatus, Pod, PodStatus};
use kube::{api::DynamicObject, ResourceExt};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PodBinding {
    pub sandbox_name: String,
    pub sandbox_uid: String,
    pub pod_name: String,
    pub pod_uid: String,
    pub pod_ip: std::net::IpAddr,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_generation: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_container_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_restart_count: Option<i32>,
}

pub(in crate::agent_sandbox) fn is_resumed_native_vct_running(object: &DynamicObject) -> bool {
    if object.metadata.deletion_timestamp.is_some()
        || object
            .data
            .pointer("/spec/operatingMode")
            .and_then(serde_json::Value::as_str)
            != Some("Running")
    {
        return false;
    }
    let Some(generation) = object
        .annotations()
        .get("cma/runtime-generation")
        .and_then(|value| value.parse::<u64>().ok())
    else {
        return false;
    };
    let Some(encoded) = object.annotations().get(NATIVE_HOME_ANNOTATION) else {
        return false;
    };
    serde_json::from_str::<NativePoolHomeOrigin>(encoded)
        .is_ok_and(|origin| pool::is_resumed_native_vct_generation(&origin, generation))
}

fn routable_pod_ip(status: &PodStatus) -> Result<std::net::IpAddr> {
    let ip: std::net::IpAddr = status
        .pod_ip
        .as_ref()
        .and_then(|ip| ip.parse().ok())
        .ok_or_else(|| unavailable("Pod has no valid IP"))?;
    if ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || matches!(ip, std::net::IpAddr::V4(v) if v.is_link_local())
        || matches!(ip, std::net::IpAddr::V6(v) if v.is_unicast_link_local())
    {
        return Err(rejected("Pod address is not routable"));
    }
    Ok(ip)
}

fn build_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
    ip: std::net::IpAddr,
    container: Option<&ContainerStatus>,
) -> Result<PodBinding> {
    Ok(PodBinding {
        sandbox_name: object.name_any(),
        sandbox_uid: object
            .uid()
            .ok_or_else(|| rejected("Sandbox UID missing"))?,
        pod_name: pod.name_any(),
        pod_uid: pod
            .uid()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| rejected("Pod UID missing"))?,
        pod_ip: ip,
        runtime_generation: object
            .annotations()
            .get("cma/runtime-generation")
            .and_then(|value| value.parse().ok()),
        runtime_container_id: container.and_then(|container| container.container_id.clone()),
        runtime_restart_count: container.map(|container| container.restart_count),
    })
}

pub(in crate::agent_sandbox) fn pod_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<PodBinding> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| unavailable("Pod status missing"))?;
    if pod.metadata.deletion_timestamp.is_some()
        || status.phase.as_deref() != Some("Running")
        || !status
            .conditions
            .as_ref()
            .is_some_and(|cs| cs.iter().any(|c| c.type_ == "Ready" && c.status == "True"))
    {
        return Err(unavailable("Pod is not ready"));
    }
    let ip = routable_pod_ip(status)?;
    let container = status.container_statuses.as_ref().and_then(|containers| {
        containers.iter().find(|container| {
            container.name == "runtime"
                && container
                    .state
                    .as_ref()
                    .is_some_and(|state| state.running.is_some())
        })
    });
    build_pod_binding(object, pod, ip, container)
}

/// Resumed native-VCT Pods can accept assignment as soon as the `runtime` container
/// is Running with a routable IP and container ID, without waiting for kubelet's 1s readinessProbe.
pub(in crate::agent_sandbox) fn pod_started_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<PodBinding> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| unavailable("Pod status missing"))?;
    if pod.metadata.deletion_timestamp.is_some() || status.phase.as_deref() != Some("Running") {
        return Err(unavailable("Pod is not started"));
    }
    let ip = routable_pod_ip(status)?;
    let container = status
        .container_statuses
        .as_ref()
        .and_then(|containers| {
            containers.iter().find(|container| {
                container.name == "runtime"
                    && container.restart_count >= 0
                    && container
                        .container_id
                        .as_deref()
                        .is_some_and(|id| !id.is_empty())
                    && container.state.as_ref().is_some_and(|state| {
                        state.running.is_some()
                            && state.waiting.is_none()
                            && state.terminated.is_none()
                    })
            })
        })
        .ok_or_else(|| unavailable("Pod runtime container is not started"))?;
    build_pod_binding(object, pod, ip, Some(container))
}

pub(in crate::agent_sandbox) fn runtime_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<PodBinding> {
    if is_resumed_native_vct_running(object) {
        match pod_started_binding(object, pod) {
            Ok(binding) => Ok(binding),
            Err(AdapterError::Unavailable(_)) if ready(object) => pod_binding(object, pod),
            Err(error) => Err(error),
        }
    } else {
        pod_binding(object, pod)
    }
}

/// Retirement may observe an owned Pod before it has a reachable endpoint.
pub(in crate::agent_sandbox) fn retirement_pod_binding(
    object: &DynamicObject,
    pod: &Pod,
) -> Result<Option<PodBinding>> {
    let status = pod
        .status
        .as_ref()
        .ok_or_else(|| unavailable("Pod status missing"))?;
    if pod.metadata.deletion_timestamp.is_some() {
        return Err(unavailable("retirement Pod is being replaced or deleted"));
    }
    match status.phase.as_deref() {
        Some("Pending") => return Ok(None),
        Some("Running") => {}
        _ => return Err(unavailable("retirement Pod phase is unknown")),
    }
    let ready = status
        .conditions
        .as_ref()
        .is_some_and(|cs| cs.iter().any(|c| c.type_ == "Ready" && c.status == "True"));
    let crash_loop = status.container_statuses.iter().flatten().any(|container| {
        container.name == "runtime"
            && container
                .state
                .as_ref()
                .and_then(|state| state.waiting.as_ref())
                .and_then(|waiting| waiting.reason.as_deref())
                == Some("CrashLoopBackOff")
    });
    if !ready || crash_loop || status.pod_ip.as_deref().is_none_or(str::is_empty) {
        return Ok(None);
    }
    pod_binding(object, pod).map(Some)
}
