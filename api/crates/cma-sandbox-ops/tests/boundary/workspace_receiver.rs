use std::cmp::Ordering;

use cma_sandbox_ops::workspace_worker::receiver_rules::{
    workspace_receiver_handle_matches, workspace_receiver_lease_live,
    workspace_receiver_parent_allowed,
};

#[test]
fn receiver_confirmation_only_applies_to_bootstrapped_parents() {
    assert!(workspace_receiver_parent_allowed("active"));
    assert!(workspace_receiver_parent_allowed("provisioning"));
    for status in [
        "pausing", "paused", "reviving", "rotating", "retiring", "failed", "retired",
    ] {
        assert!(!workspace_receiver_parent_allowed(status));
    }
}

#[test]
fn receiver_is_bound_to_the_exact_handle() {
    assert!(workspace_receiver_handle_matches("runtime", "runtime"));
    assert!(!workspace_receiver_handle_matches(
        "runtime",
        "another-runtime"
    ));
    assert!(!workspace_receiver_handle_matches("runtime", ""));
}

#[test]
fn receiver_expiration_is_exclusive() {
    assert!(workspace_receiver_lease_live(Ordering::Less));
    assert!(!workspace_receiver_lease_live(Ordering::Equal));
    assert!(!workspace_receiver_lease_live(Ordering::Greater));
}
