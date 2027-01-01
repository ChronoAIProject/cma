//! State and deadline rules for the native Claim readiness guard.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("claim_readiness_policy_spec.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CreateReadinessRoute {
    Ordinary,
    GuardedWatch,
    GuardedGet,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures create_readiness_route_rule(guard_enabled, has_reflector, result)))]
pub fn create_readiness_route(guard_enabled: bool, has_reflector: bool) -> CreateReadinessRoute {
    match (guard_enabled, has_reflector) {
        (false, _) => CreateReadinessRoute::Ordinary,
        (true, true) => CreateReadinessRoute::GuardedWatch,
        (true, false) => CreateReadinessRoute::GuardedGet,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_pending_schedule_rule(deleting, has_spec, node_name, phase, result)))]
pub fn claim_readiness_pending_schedule(
    deleting: bool,
    has_spec: bool,
    node_name: Option<&str>,
    phase: Option<&str>,
) -> bool {
    !deleting
        && has_spec
        && match node_name {
            Some(name) => name.is_empty(),
            None => true,
        }
        && matches!(phase, Some(phase) if phase == "Pending")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_restart_rule(previous, current_uid, current_count, result)))]
pub fn claim_readiness_restart(
    previous: Option<(&str, i32)>,
    current_uid: &str,
    current_count: i32,
) -> bool {
    matches!(previous, Some((uid, count)) if uid == current_uid && current_count > count)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_recheck_limit_rule(timed_out, remaining_nanos, result)))]
pub fn claim_readiness_recheck_limit(timed_out: bool, remaining_nanos: Option<u128>) -> bool {
    timed_out && matches!(remaining_nanos, Some(remaining) if remaining > 0)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_pod_scheduled_rule(kind, status, result)))]
pub fn claim_readiness_pod_scheduled(kind: &str, status: &str) -> bool {
    kind == "PodScheduled" && status == "False"
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_first_schedule_condition_rule(conditions@, result)))]
pub fn claim_first_schedule_condition(conditions: &[(&str, &str)]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= conditions@.len(),
            claim_schedule_prefix_has_no_match(conditions@, index as int),
        decreases conditions@.len() - index,
    ))]
    while index < conditions.len() {
        let (kind, status) = conditions[index];
        if claim_readiness_pod_scheduled(kind, status) {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_first_runtime_container_rule(names@, result)))]
pub fn claim_first_runtime_container(names: &[&str]) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= names@.len(),
            claim_runtime_prefix_has_no_match(names@, index as int),
        decreases names@.len() - index,
    ))]
    while index < names.len() {
        if names[index] == "runtime" {
            return Some(index);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_unschedulable_rule(deleting, reason, result)))]
pub fn claim_readiness_unschedulable(deleting: bool, reason: Option<&str>) -> bool {
    !deleting && matches!(reason, Some(reason) if reason == "Unschedulable")
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_terminal_rule(reason, result)))]
pub fn claim_readiness_terminal(reason: &str) -> Option<&'static str> {
    if reason == "CrashLoopBackOff" {
        Some("CrashLoopBackOff")
    } else if reason == "ImagePullBackOff" {
        Some("ImagePullBackOff")
    } else if reason == "ErrImagePull" {
        Some("ErrImagePull")
    } else if reason == "CreateContainerConfigError" {
        Some("CreateContainerConfigError")
    } else if reason == "InvalidImageName" {
        Some("InvalidImageName")
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_inactive_rule(member_deleting, pod_deleting, phase, terminated, result)))]
pub fn claim_readiness_inactive(
    member_deleting: bool,
    pod_deleting: bool,
    phase: Option<&str>,
    terminated: bool,
) -> bool {
    member_deleting
        || pod_deleting
        || matches!(phase, Some(phase) if phase == "Failed" || phase == "Succeeded")
        || terminated
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_readiness_ready_rule(member_ready, member_deleting, container_ready, container_running, result)))]
pub fn claim_readiness_ready(
    member_ready: bool,
    member_deleting: bool,
    container_ready: bool,
    container_running: bool,
) -> bool {
    member_ready && !member_deleting && container_ready && container_running
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimWaiting {
    None,
    CrashLoop,
    ContainerBlocked,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_waiting_failure_rule(member_deleting, pod_deleting, observed, result)))]
pub fn claim_waiting_failure(
    member_deleting: bool,
    pod_deleting: bool,
    observed: Option<&str>,
) -> ClaimWaiting {
    if member_deleting || pod_deleting {
        return ClaimWaiting::None;
    }
    let Some(observed) = observed else {
        return ClaimWaiting::None;
    };
    match claim_readiness_terminal(observed) {
        Some(reason) if reason == "CrashLoopBackOff" => ClaimWaiting::CrashLoop,
        Some(_) => ClaimWaiting::ContainerBlocked,
        None => ClaimWaiting::None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimObservationError<E> {
    Unavailable(E),
    Capacity(E),
    Other(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_binding_observation_rule(observed, result)))]
pub fn claim_binding_observation<T, E>(
    observed: Result<T, ClaimObservationError<E>>,
) -> Result<Option<T>, E> {
    match observed {
        Ok(value) => Ok(Some(value)),
        Err(ClaimObservationError::Unavailable(_)) => Ok(None),
        Err(ClaimObservationError::Capacity(error) | ClaimObservationError::Other(error)) => {
            Err(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_recheck_on_time_rule(observed, remaining, result)))]
pub fn claim_recheck_on_time<T>(observed: Option<T>, remaining: Option<u128>) -> Option<T> {
    if matches!(remaining, Some(nanos) if nanos > 0) {
        observed
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRecheckDecision<T, E> {
    Timeout(Result<T, E>),
    Inactive,
    Ready(T),
    Pending,
    Unavailable(Result<T, E>),
    Refused(E),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRecheckObservation<T, E> {
    Inactive,
    Binding(Result<Option<T>, ClaimObservationError<E>>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_recheck_decision_rule(initial, observed, result)))]
pub fn claim_recheck_decision<T, E>(
    initial: Result<T, E>,
    observed: Option<ClaimRecheckObservation<T, E>>,
) -> ClaimRecheckDecision<T, E> {
    match observed {
        None => ClaimRecheckDecision::Timeout(initial),
        Some(ClaimRecheckObservation::Inactive) => ClaimRecheckDecision::Inactive,
        Some(ClaimRecheckObservation::Binding(Ok(Some(binding)))) => {
            ClaimRecheckDecision::Ready(binding)
        }
        Some(ClaimRecheckObservation::Binding(Ok(None))) => ClaimRecheckDecision::Pending,
        Some(ClaimRecheckObservation::Binding(Err(
            ClaimObservationError::Unavailable(_) | ClaimObservationError::Capacity(_),
        ))) => ClaimRecheckDecision::Unavailable(initial),
        Some(ClaimRecheckObservation::Binding(Err(ClaimObservationError::Other(error)))) => {
            ClaimRecheckDecision::Refused(error)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_live_terminal_reason_rule(deleting, observed, result)))]
pub fn claim_live_terminal_reason(deleting: bool, observed: &str) -> Option<&'static str> {
    if deleting {
        None
    } else {
        claim_readiness_terminal(observed)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures claim_recheck_inactive_rule(inactive, remaining, result)))]
pub fn claim_recheck_inactive(inactive: bool, remaining: Option<u128>) -> bool {
    inactive && matches!(remaining, Some(nanos) if nanos > 0)
}
