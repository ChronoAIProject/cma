verus! {

pub open spec fn create_readiness_route_rule(
    guard_enabled: bool, has_reflector: bool, result: CreateReadinessRoute,
) -> bool {
    &&& (result is Ordinary <==> !guard_enabled)
    &&& (result is GuardedWatch <==> guard_enabled && has_reflector)
    &&& (result is GuardedGet <==> guard_enabled && !has_reflector)
}

pub open spec fn claim_readiness_pending_schedule_rule(deleting: bool, has_spec: bool, node_name: Option<&str>, phase: Option<&str>, result: bool) -> bool {
    result <==> !deleting && has_spec && (!node_name.is_some() || node_name.unwrap()@.len() == 0)
        && phase.is_some() && phase.unwrap()@ == "Pending"@
}

pub open spec fn claim_readiness_restart_rule(previous: Option<(&str, i32)>, current_uid: &str, current_count: i32, result: bool) -> bool {
    result <==> previous.is_some() && previous.unwrap().0@ == current_uid@ && previous.unwrap().1 < current_count
}

pub open spec fn claim_readiness_recheck_limit_rule(timed_out: bool, remaining_nanos: Option<u128>, result: bool) -> bool {
    result <==> timed_out && remaining_nanos.is_some() && remaining_nanos.unwrap() > 0
}

pub open spec fn claim_pending_scheduler_condition(kind: &str, status: &str) -> bool {
    kind@ == "PodScheduled"@ && status@ == "False"@
}

pub open spec fn claim_readiness_pod_scheduled_rule(kind: &str, status: &str, result: bool) -> bool {
    result <==> claim_pending_scheduler_condition(kind, status)
}

pub open spec fn claim_readiness_unschedulable_rule(deleting: bool, reason: Option<&str>, result: bool) -> bool {
    result <==> !deleting && reason.is_some() && reason.unwrap()@ == "Unschedulable"@
}

pub open spec fn claim_terminal_waiting_outcome(reason: &str, result: Option<&str>) -> bool {
    let known = reason@ == "CrashLoopBackOff"@ || reason@ == "ImagePullBackOff"@
        || reason@ == "ErrImagePull"@ || reason@ == "CreateContainerConfigError"@ || reason@ == "InvalidImageName"@;
    (result.is_some() <==> known) && (result.is_some() ==> result.unwrap()@ == reason@)
}

pub open spec fn claim_readiness_terminal_rule(reason: &str, result: Option<&'static str>) -> bool {
    claim_terminal_waiting_outcome(reason, result)
}

pub open spec fn claim_readiness_inactive_rule(member_deleting: bool, pod_deleting: bool, phase: Option<&str>, terminated: bool, result: bool) -> bool {
    result <==> member_deleting || pod_deleting || terminated ||
        (phase.is_some() && (phase.unwrap()@ == "Failed"@ || phase.unwrap()@ == "Succeeded"@))
}

pub open spec fn claim_readiness_ready_rule(member_ready: bool, member_deleting: bool, container_ready: bool, container_running: bool, result: bool) -> bool {
    result <==> member_ready && !member_deleting && container_ready && container_running
}

pub open spec fn claim_waiting_failure_rule(
    member_deleting: bool, pod_deleting: bool, observed: Option<&str>, result: ClaimWaiting,
) -> bool {
    let live = !member_deleting && !pod_deleting && observed.is_some();
    let crash = live && observed.unwrap()@ == "CrashLoopBackOff"@;
    let blocker = live && (observed.unwrap()@ == "ImagePullBackOff"@
        || observed.unwrap()@ == "ErrImagePull"@
        || observed.unwrap()@ == "CreateContainerConfigError"@
        || observed.unwrap()@ == "InvalidImageName"@);
    &&& (result is None <==> !crash && !blocker)
    &&& (result is CrashLoop <==> crash)
    &&& (result is ContainerBlocked <==> blocker)
}

pub open spec fn claim_binding_observation_rule<T, E>(
    observed: Result<T, ClaimObservationError<E>>, result: Result<Option<T>, E>,
) -> bool {
    result == match observed {
        Ok(binding) => Ok(Some(binding)),
        Err(ClaimObservationError::Unavailable(_)) => Ok(None),
        Err(ClaimObservationError::Capacity(error)) => Err(error),
        Err(ClaimObservationError::Other(error)) => Err(error),
    }
}

pub open spec fn claim_recheck_on_time_rule<T>(observed: Option<T>, remaining: Option<u128>, result: Option<T>) -> bool {
    (remaining.is_some() && remaining.unwrap() > 0 ==> result == observed)
    && (remaining.is_none() || remaining.unwrap() == 0 ==> result.is_none())
}

pub open spec fn claim_recheck_decision_rule<T, E>(
    initial: Result<T, E>,
    observed: Option<ClaimRecheckObservation<T, E>>,
    result: ClaimRecheckDecision<T, E>,
) -> bool {
    match observed {
        None => result == ClaimRecheckDecision::Timeout(initial),
        Some(ClaimRecheckObservation::Inactive) => result is Inactive,
        Some(ClaimRecheckObservation::Binding(Ok(Some(binding)))) => result == ClaimRecheckDecision::Ready(binding),
        Some(ClaimRecheckObservation::Binding(Ok(None))) => result is Pending,
        Some(ClaimRecheckObservation::Binding(Err(ClaimObservationError::Other(error)))) => result == ClaimRecheckDecision::Refused(error),
        Some(ClaimRecheckObservation::Binding(Err(_))) => result == ClaimRecheckDecision::Unavailable(initial),
    }
}

pub open spec fn claim_live_terminal_reason_rule(deleting: bool, observed: &str, result: Option<&str>) -> bool {
    if deleting { result.is_none() } else { claim_terminal_waiting_outcome(observed, result) }
}

pub open spec fn claim_recheck_inactive_rule(inactive: bool, remaining: Option<u128>, result: bool) -> bool {
    result <==> inactive && remaining.is_some() && remaining.unwrap() > 0
}

pub open spec fn claim_schedule_prefix_has_no_match(conditions: Seq<(&str, &str)>, end: int) -> bool {
    forall |index: int| 0 <= index < end ==>
        !claim_pending_scheduler_condition((#[trigger] conditions[index]).0, conditions[index].1)
}

pub open spec fn claim_first_schedule_condition_rule(
    conditions: Seq<(&str, &str)>, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < conditions.len()
            && claim_pending_scheduler_condition(conditions[index as int].0, conditions[index as int].1)
            && claim_schedule_prefix_has_no_match(conditions, index as int),
        None => claim_schedule_prefix_has_no_match(conditions, conditions.len() as int),
    }
}

pub open spec fn claim_runtime_prefix_has_no_match(names: Seq<&str>, end: int) -> bool {
    forall |index: int| 0 <= index < end ==> (#[trigger] names[index])@ != "runtime"@
}

pub open spec fn claim_first_runtime_container_rule(names: Seq<&str>, result: Option<usize>) -> bool {
    match result {
        Some(index) => index < names.len() && names[index as int]@ == "runtime"@
            && claim_runtime_prefix_has_no_match(names, index as int),
        None => claim_runtime_prefix_has_no_match(names, names.len() as int),
    }
}


}
