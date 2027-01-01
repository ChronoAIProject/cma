verus! {

pub open spec fn startup_owned_pod_rule(
    name: &str, uid: Option<&str>, expected_name: &str, expected_uid: &str, result: bool,
) -> bool {
    result <==> name@ == expected_name@ && match uid {
        Some(value) => value@ == expected_uid@,
        None => false,
    }
}

pub open spec fn startup_boot_binding_rule(deleting: bool, ready: Option<bool>, result: bool) -> bool {
    result <==> !deleting && ready == Some(true)
}

pub open spec fn startup_cold_member_rule(name: &str, claim_name: &str, result: bool) -> bool {
    result <==> name@ == claim_name@
}

pub open spec fn startup_ready_signal(kind: &str, status: &str) -> bool {
    kind@ == "Ready"@ && status@ == "True"@
}

pub open spec fn startup_ready_condition_rule(kind: &str, status: &str, result: bool) -> bool {
    result <==> startup_ready_signal(kind, status)
}

pub open spec fn startup_nonready_prefix(conditions: Seq<(&str, &str)>, end: int) -> bool {
    forall |index: int| 0 <= index < end ==>
        !startup_ready_signal((#[trigger] conditions[index]).0, conditions[index].1)
}

pub open spec fn startup_has_ready_condition_rule(conditions: Seq<(&str, &str)>, result: bool) -> bool {
    result <==> exists |index: int| 0 <= index < conditions.len()
        && startup_ready_signal((#[trigger] conditions[index]).0, conditions[index].1)
}

pub open spec fn startup_history_phase_rule(
    deleting: bool, phase: Option<&str>, ready: bool, result: bool,
) -> bool {
    result <==> !deleting && ready && match phase {
        Some(value) => value@ == "Running"@,
        None => false,
    }
}

pub open spec fn startup_history_binding_rule(
    ready: bool, restart: i32, expected_restart: Option<i32>, process: &str,
    expected_process: Option<&str>, previous: Option<&str>, exit: i32, result: bool,
) -> bool {
    result <==> ready && expected_restart == Some(restart) && exit != 0
        && match (expected_process, previous) {
            (Some(expected), Some(prior)) =>
                expected@ == process@ && prior@.len() > 0 && prior@ != process@,
            _ => false,
        }
}

pub open spec fn startup_prior_or_current_rule<T>(
    current: Option<&T>, prior: Option<&T>, waiting_reason: Option<&str>, result: Option<&T>,
) -> bool {
    result == match (current, waiting_reason) {
        (Some(now), _) => Some(now),
        (None, Some(waiting)) if waiting@ == "CrashLoopBackOff"@ => prior,
        _ => None,
    }
}

pub open spec fn startup_birth_order_rule(older: i128, newer: i128, result: bool) -> bool {
    result <==> older <= newer
}

pub open spec fn startup_history_can_sample_rule(finished: i128, current_started: i128, result: bool) -> bool {
    result <==> finished <= current_started
}

pub open spec fn startup_history_time_rule(
    started: i128, finished: i128, current_started: i128, now: Option<i128>, result: bool,
) -> bool {
    result <==> started <= finished && finished <= current_started
        && match now { Some(now) => current_started <= now, None => false }
}

pub open spec fn startup_exhaustion_rule(
    deleting: bool, ready: bool, restart: i32, start_limit: u32, failed: bool,
    process: &str, result: Option<u32>,
) -> bool {
    result == if !deleting && !ready && restart >= 0 && restart as int + 1 >= start_limit
        && failed && process@.len() > 0 {
        Some((restart as int + 1) as u32)
    } else {
        None
    }
}

pub open spec fn startup_exhaustion_eligible_rule(deleting: bool, ready: Option<bool>, result: bool) -> bool {
    result <==> !deleting && (ready is None || ready == Some(false))
}

pub open spec fn startup_failure_class_rule(
    reason: Option<&str>, signal: Option<i32>, exit: i32, result: (bool, StartupFailureRoute),
) -> bool {
    let oom = match reason { Some(value) => value@ == "OOMKilled"@, None => false };
    let has_signal = match signal { Some(value) => value != 0, None => false };
    result.0 == (oom || exit != 0)
        && result.1 == if oom {
            StartupFailureRoute::OutOfMemory
        } else if has_signal {
            StartupFailureRoute::Terminated
        } else {
            StartupFailureRoute::ExitedBeforeServing
        }
}

}
