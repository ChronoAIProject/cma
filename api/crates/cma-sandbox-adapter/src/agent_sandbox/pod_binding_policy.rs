//! Exact Pod evidence used to bind a native runtime.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pod_binding_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PodBindingError {
    Unavailable(&'static str),
    Rejected(&'static str),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_running_rule(deleting, phase, result)))]
pub fn binding_running(deleting: bool, phase: Option<&str>) -> bool {
    !deleting && matches!(phase, Some(phase) if phase == "Running")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_ready_condition_rule(kind, status, result)))]
pub fn binding_ready_condition(kind: &str, status: &str) -> bool {
    kind == "Ready" && status == "True"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_routable_rule(loopback, unspecified, multicast, link_local, result)))]
pub fn binding_routable(
    loopback: bool,
    unspecified: bool,
    multicast: bool,
    link_local: bool,
) -> bool {
    !loopback && !unspecified && !multicast && !link_local
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_runtime_container_rule(name, running, result)))]
pub fn binding_runtime_container(name: &str, running: bool) -> bool {
    name == "runtime" && running
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_started_container_rule(name, restart_count, container_id, running, waiting, terminated, result)))]
pub fn binding_started_container(
    name: &str,
    restart_count: i32,
    container_id: Option<&str>,
    running: bool,
    waiting: bool,
    terminated: bool,
) -> bool {
    binding_runtime_container(name, running)
        && restart_count >= 0
        && matches!(container_id, Some(id) if !id.is_empty())
        && !waiting
        && !terminated
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_uids_rule(sandbox, pod, result)))]
pub fn binding_uids<'a>(
    sandbox: Option<&'a str>,
    pod: Option<&'a str>,
) -> Result<(&'a str, &'a str), PodBindingError> {
    let Some(sandbox) = sandbox else {
        return Err(PodBindingError::Rejected("Sandbox UID missing"));
    };
    match pod {
        Some(pod) if !pod.is_empty() => Ok((sandbox, pod)),
        _ => Err(PodBindingError::Rejected("Pod UID missing")),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_may_try_ready_rule(error, result)))]
pub fn binding_may_try_ready(error: &PodBindingError) -> bool {
    matches!(error, PodBindingError::Unavailable(_))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_retirement_phase_rule(deleting, phase, result)))]
pub fn binding_retirement_phase(
    deleting: bool,
    phase: Option<&str>,
) -> Result<bool, PodBindingError> {
    if deleting {
        return Err(PodBindingError::Unavailable(
            "retirement Pod is being replaced or deleted",
        ));
    }
    match phase {
        Some(phase) if phase == "Running" => Ok(true),
        Some(phase) if phase == "Pending" => Ok(false),
        _ => Err(PodBindingError::Unavailable(
            "retirement Pod phase is unknown",
        )),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_crash_loop_rule(name, reason, result)))]
pub fn binding_crash_loop(name: &str, reason: Option<&str>) -> bool {
    name == "runtime" && matches!(reason, Some(reason) if reason == "CrashLoopBackOff")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures binding_retirement_observation_rule(ready, crash_loop, ip, result)))]
pub fn binding_retirement_observation(ready: bool, crash_loop: bool, ip: Option<&str>) -> bool {
    ready && !crash_loop && matches!(ip, Some(ip) if !ip.is_empty())
}
