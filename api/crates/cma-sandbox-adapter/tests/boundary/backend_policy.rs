use cma_sandbox_adapter::hosted_backend_policy::*;

#[test]
fn restart_and_stop_require_exact_evidence() {
    let stamp = || MutationStamp { fence: 8, operation: "start", slot: "agent" };
    assert!(restart_receipt(stamp(), stamp(), "original", "original"));
    assert!(!restart_receipt(stamp(), stamp(), "original", "other"));
    assert!(stop_receipt(stamp(), stamp(), 0));
    assert!(!stop_receipt(stamp(), stamp(), 1));
    assert!(!stop_receipt(stamp(), MutationStamp { fence: 9, ..stamp() }, 0));
}

#[test]
fn configured_routes_and_deadline_preserve_presence() {
    assert!(scoped_home_routes_missing(false, true));
    assert!(!scoped_home_routes_missing(false, false));
    assert!(!scoped_home_routes_missing(true, true));
    assert!(funded_deadline(Some(0)));
    assert!(!funded_deadline(None));
}

#[test]
fn nonexecuting_proof_checks_every_observation() {
    let idle = IdleBootstrapView { version: 1, pid_start_ticks: 7, binary_sha256: "binary", process_sha256: "process" };
    let original = NonexecutingProofView { version: 1, idle_bootstrap: Some(idle), handle: "handle", request_sha256: "request", home_identity: "home",
        sandbox_generation: 1, sandbox_resource_version: "s-rv", pod_name: "pod", pod_uid: "uid", pod_resource_version: "p-rv",
        runtime_container_id: "container", runtime_restart_count: 0, state_sha256: "state" };
    assert!(nonexecuting_proof_matches(Some(original), original));
    assert!(!nonexecuting_proof_matches(None, original));
    for changed in [
        NonexecutingProofView { version: 2, ..original },
        NonexecutingProofView { idle_bootstrap: None, ..original },
        NonexecutingProofView { idle_bootstrap: Some(IdleBootstrapView { version: 2, ..idle }), ..original },
        NonexecutingProofView { idle_bootstrap: Some(IdleBootstrapView { pid_start_ticks: 8, ..idle }), ..original },
        NonexecutingProofView { idle_bootstrap: Some(IdleBootstrapView { binary_sha256: "other", ..idle }), ..original },
        NonexecutingProofView { idle_bootstrap: Some(IdleBootstrapView { process_sha256: "other", ..idle }), ..original },
        NonexecutingProofView { handle: "other", ..original },
        NonexecutingProofView { request_sha256: "other", ..original },
        NonexecutingProofView { home_identity: "other", ..original },
        NonexecutingProofView { sandbox_generation: 2, ..original },
        NonexecutingProofView { sandbox_resource_version: "other", ..original },
        NonexecutingProofView { pod_name: "other", ..original },
        NonexecutingProofView { pod_uid: "other", ..original },
        NonexecutingProofView { pod_resource_version: "other", ..original },
        NonexecutingProofView { runtime_container_id: "other", ..original },
        NonexecutingProofView { runtime_restart_count: 1, ..original },
        NonexecutingProofView { state_sha256: "other", ..original },
    ] {
        assert!(!nonexecuting_proof_matches(Some(changed), original));
    }
}

#[test]
fn retirement_uses_the_dedicated_suspension_observation() {
    assert_eq!(retained_suspension_observation(true), SuspensionObservation::Retirement);
    assert_eq!(retained_suspension_observation(false), SuspensionObservation::Ordinary);
}
