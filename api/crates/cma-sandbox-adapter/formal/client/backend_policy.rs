use cma_sandbox_adapter::hosted_backend_policy::*;
use vstd::prelude::*;

verus! {
pub fn check_restart_receipt() {
    let same = restart_receipt(MutationStamp { fence: 7, operation: "operation", slot: "agent" },
        MutationStamp { fence: 7, operation: "operation", slot: "agent" }, "c", "c");
    let foreign = restart_receipt(MutationStamp { fence: 7, operation: "operation", slot: "agent" },
        MutationStamp { fence: 7, operation: "operation", slot: "agent" }, "c", "other");
    assert(same && !foreign); // checks restart_receipt_rule with check_restart_receipt in backend_policy::restart_and_stop_require_exact_evidence
}
pub fn check_stop_receipt() {
    let exact = stop_receipt(MutationStamp { fence: 7, operation: "write", slot: "agent" },
        MutationStamp { fence: 7, operation: "write", slot: "agent" }, 0);
    let live = stop_receipt(MutationStamp { fence: 7, operation: "write", slot: "agent" },
        MutationStamp { fence: 7, operation: "write", slot: "agent" }, 1);
    assert(exact && !live); // checks stop_receipt_rule with check_stop_receipt in backend_policy::restart_and_stop_require_exact_evidence
}
pub fn check_scoped_home_routes_missing() {
    let scoped = scoped_home_routes_missing(false, true);
    let legacy = scoped_home_routes_missing(false, false);
    assert(scoped && !legacy); // checks scoped_home_routes_missing_rule with check_scoped_home_routes_missing in backend_policy::configured_routes_and_deadline_preserve_presence
}
pub fn check_funded_deadline() {
    let present = funded_deadline(Some(0));
    let absent = funded_deadline(None);
    assert(present && !absent); // checks funded_deadline_rule with check_funded_deadline in backend_policy::configured_routes_and_deadline_preserve_presence
}

pub fn check_idle_bootstrap_proof() {
    let original = IdleBootstrapView { version: 1, pid_start_ticks: 7, binary_sha256: "binary", process_sha256: "process" };
    let changed = IdleBootstrapView { process_sha256: "other", ..original };
    let same = idle_bootstrap_proof_matches(Some(original), Some(original));
    let missing = idle_bootstrap_proof_matches(None, Some(original));
    let different = idle_bootstrap_proof_matches(Some(changed), Some(original));
    assert(same && !missing && !different); // checks hosted_idle_bootstrap_readback_rule with check_idle_bootstrap_proof in backend_policy::nonexecuting_proof_checks_every_observation
}
pub fn check_nonexecuting_proof() {
    let original = NonexecutingProofView { version: 1, idle_bootstrap: None, handle: "handle", request_sha256: "request", home_identity: "home",
        sandbox_generation: 1, sandbox_resource_version: "s-rv", pod_name: "pod", pod_uid: "uid", pod_resource_version: "p-rv",
        runtime_container_id: "container", runtime_restart_count: 0, state_sha256: "state" };
    let changed = NonexecutingProofView { state_sha256: "other", ..original };
    let same = nonexecuting_proof_matches(Some(original), original);
    let missing = nonexecuting_proof_matches(None, original);
    let different = nonexecuting_proof_matches(Some(changed), original);
    assert(same && !missing && !different); // checks nonexecuting_proof_rule with check_nonexecuting_proof in backend_policy::nonexecuting_proof_checks_every_observation
}

pub fn check_retained_suspension_observation() {
    let retired = retained_suspension_observation(true);
    let ordinary = retained_suspension_observation(false);
    assert(retired == SuspensionObservation::Retirement && ordinary == SuspensionObservation::Ordinary); // checks retained_suspension_observation_rule with check_retained_suspension_observation in backend_policy::retirement_uses_the_dedicated_suspension_observation
}
}
