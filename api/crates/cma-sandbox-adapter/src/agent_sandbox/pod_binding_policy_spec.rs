verus! {

pub open spec fn binding_running_rule(deleting: bool, phase: Option<&str>, result: bool) -> bool {
    result <==> !deleting && phase.is_some() && phase.unwrap()@ == "Running"@
}

pub open spec fn binding_ready_condition_rule(kind: &str, status: &str, result: bool) -> bool {
    result <==> kind@ == "Ready"@ && status@ == "True"@
}

pub open spec fn binding_routable_rule(
    loopback: bool, unspecified: bool, multicast: bool, link_local: bool, result: bool,
) -> bool {
    result <==> !(loopback || unspecified || multicast || link_local)
}

pub open spec fn binding_runtime_container_rule(name: &str, running: bool, result: bool) -> bool {
    result <==> name@ == "runtime"@ && running
}

pub open spec fn binding_started_container_rule(
    name: &str, restart_count: i32, container_id: Option<&str>,
    running: bool, waiting: bool, terminated: bool, result: bool,
) -> bool {
    result <==> {
        &&& name@ == "runtime"@
        &&& running && !waiting && !terminated
        &&& restart_count >= 0
        &&& container_id.is_some() && container_id.unwrap()@.len() > 0
    }
}

pub open spec fn binding_uids_rule(
    sandbox: Option<&str>, pod: Option<&str>, result: Result<(&str, &str), PodBindingError>,
) -> bool {
    if sandbox.is_none() {
        match result {
            Err(PodBindingError::Rejected(reason)) => reason@ == "Sandbox UID missing"@,
            _ => false,
        }
    } else if pod.is_none() || pod.unwrap()@.len() == 0 {
        match result {
            Err(PodBindingError::Rejected(reason)) => reason@ == "Pod UID missing"@,
            _ => false,
        }
    } else {
        result == Ok((sandbox.unwrap(), pod.unwrap()))
    }
}

pub open spec fn binding_may_try_ready_rule(error: &PodBindingError, result: bool) -> bool {
    result <==> error is Unavailable
}

pub open spec fn binding_retirement_phase_rule(
    deleting: bool, phase: Option<&str>, result: Result<bool, PodBindingError>,
) -> bool {
    if deleting {
        match result {
            Err(PodBindingError::Unavailable(reason)) => {
                reason@ == "retirement Pod is being replaced or deleted"@
            },
            _ => false,
        }
    } else if phase.is_some() && phase.unwrap()@ == "Running"@ {
        result == Ok(true)
    } else if phase.is_some() && phase.unwrap()@ == "Pending"@ {
        result == Ok(false)
    } else {
        match result {
            Err(PodBindingError::Unavailable(reason)) => reason@ == "retirement Pod phase is unknown"@,
            _ => false,
        }
    }
}

pub open spec fn binding_crash_loop_rule(name: &str, reason: Option<&str>, result: bool) -> bool {
    result <==> name@ == "runtime"@ && reason.is_some() && reason.unwrap()@ == "CrashLoopBackOff"@
}

pub open spec fn binding_retirement_observation_rule(
    ready: bool, crash_loop: bool, ip: Option<&str>, result: bool,
) -> bool {
    result <==> ready && !crash_loop && ip.is_some() && ip.unwrap()@.len() > 0
}

}
