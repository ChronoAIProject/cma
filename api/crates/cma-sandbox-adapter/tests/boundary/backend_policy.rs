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
