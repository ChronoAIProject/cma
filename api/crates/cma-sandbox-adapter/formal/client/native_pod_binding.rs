use cma_sandbox_adapter::pod_binding_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_running_pod_phase() {
    let running = binding_running(false, Some("Running"));
    let deleting = binding_running(true, Some("Running"));
    let pending = binding_running(false, Some("Pending"));
    let missing = binding_running(false, None);
    assert(running && !deleting && !pending && !missing); // checks binding_running_rule with native_pod_binding::checks_running_pod_phase in native_pod_binding::pod_binding_checks_readiness_identity_and_address
}

pub fn checks_exact_ready_condition() {
    let ready = binding_ready_condition("Ready", "True");
    let other = binding_ready_condition("ContainersReady", "True");
    let false_ready = binding_ready_condition("Ready", "False");
    assert(ready && !other && !false_ready); // checks binding_ready_condition_rule with native_pod_binding::checks_exact_ready_condition in native_pod_binding::pod_binding_checks_readiness_identity_and_address
}

pub fn checks_address_classifications() {
    let route = binding_routable(false, false, false, false);
    let loopback = binding_routable(true, false, false, false);
    let unspecified = binding_routable(false, true, false, false);
    let multicast = binding_routable(false, false, true, false);
    let link_local = binding_routable(false, false, false, true);
    assert(route && !loopback && !unspecified && !multicast && !link_local); // checks binding_routable_rule with native_pod_binding::checks_address_classifications in native_pod_binding::pod_binding_checks_readiness_identity_and_address
}

pub fn checks_running_runtime_container() {
    let runtime = binding_runtime_container("runtime", true);
    let sidecar = binding_runtime_container("sidecar", true);
    let stopped = binding_runtime_container("runtime", false);
    assert(runtime && !sidecar && !stopped); // checks binding_runtime_container_rule with native_pod_binding::checks_running_runtime_container in native_pod_binding::pod_binding_checks_readiness_identity_and_address
}

pub fn checks_started_incarnation() {
    proof {
        reveal_strlit("id");
        reveal_strlit("");
    }
    let started = binding_started_container("runtime", 0, Some("id"), true, false, false);
    let waiting = binding_started_container("runtime", 0, Some("id"), true, true, false);
    let terminated = binding_started_container("runtime", 0, Some("id"), true, false, true);
    let no_incarnation = binding_started_container("runtime", 0, Some(""), true, false, false);
    let negative = binding_started_container("runtime", -1, Some("id"), true, false, false);
    assert(started && !waiting && !terminated && !no_incarnation && !negative); // checks binding_started_container_rule with native_pod_binding::checks_started_incarnation in native_pod_binding::pod_binding_requires_exact_started_incarnation
}

pub fn checks_original_uids() {
    proof {
        reveal_strlit("pod");
        reveal_strlit("");
    }
    let original = binding_uids(Some(""), Some("pod"));
    let missing_sandbox = binding_uids(None, None);
    let empty_pod = binding_uids(Some("sandbox"), Some(""));
    let ghost sandbox_refused = match missing_sandbox {
        Err(PodBindingError::Rejected(message)) => message@ == "Sandbox UID missing"@,
        _ => false,
    };
    let ghost pod_refused = match empty_pod {
        Err(PodBindingError::Rejected(message)) => message@ == "Pod UID missing"@,
        _ => false,
    };
    assert(original == Ok(("", "pod")) && sandbox_refused && pod_refused); // checks binding_uids_rule with native_pod_binding::checks_original_uids in native_pod_binding::pod_binding_checks_readiness_identity_and_address
}

pub fn checks_fallback_error_category() {
    let unavailable = binding_may_try_ready(&PodBindingError::Unavailable("fixture"));
    let rejected = binding_may_try_ready(&PodBindingError::Rejected("fixture"));
    assert(unavailable && !rejected); // checks binding_may_try_ready_rule with native_pod_binding::checks_fallback_error_category in native_pod_binding::pod_binding_requires_stored_resume_authority
}

pub fn checks_retirement_phase_order() {
    let running = binding_retirement_phase(false, Some("Running"));
    let pending = binding_retirement_phase(false, Some("Pending"));
    let deleting = binding_retirement_phase(true, Some("Pending"));
    let terminal = binding_retirement_phase(false, Some("Succeeded"));
    let ghost deleting_refused = match deleting {
        Err(PodBindingError::Unavailable(message)) => message@ == "retirement Pod is being replaced or deleted"@,
        _ => false,
    };
    let ghost terminal_refused = match terminal {
        Err(PodBindingError::Unavailable(message)) => message@ == "retirement Pod phase is unknown"@,
        _ => false,
    };
    assert(running == Ok(true) && pending == Ok(false) && deleting_refused && terminal_refused); // checks binding_retirement_phase_rule with native_pod_binding::checks_retirement_phase_order in native_pod_binding::retiring_pod_binding_preserves_incomplete_and_terminal_results
}

pub fn checks_exact_runtime_crash_loop() {
    let runtime = binding_crash_loop("runtime", Some("CrashLoopBackOff"));
    let sidecar = binding_crash_loop("sidecar", Some("CrashLoopBackOff"));
    let waiting = binding_crash_loop("runtime", Some("Pending"));
    assert(runtime && !sidecar && !waiting); // checks binding_crash_loop_rule with native_pod_binding::checks_exact_runtime_crash_loop in native_pod_binding::retiring_pod_binding_preserves_incomplete_and_terminal_results
}

pub fn checks_retirement_observation_presence() {
    proof {
        reveal_strlit("10.0.0.8");
        reveal_strlit("");
    }
    let observed = binding_retirement_observation(true, false, Some("10.0.0.8"));
    let empty = binding_retirement_observation(true, false, Some(""));
    let missing = binding_retirement_observation(true, false, None);
    let crash = binding_retirement_observation(true, true, Some("10.0.0.8"));
    let not_ready = binding_retirement_observation(false, false, Some("10.0.0.8"));
    assert(observed && !empty && !missing && !crash && !not_ready); // checks binding_retirement_observation_rule with native_pod_binding::checks_retirement_observation_presence in native_pod_binding::retiring_pod_binding_preserves_incomplete_and_terminal_results
}

}
