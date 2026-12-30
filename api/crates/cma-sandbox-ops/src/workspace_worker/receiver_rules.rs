use std::cmp::Ordering;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. An Active Sandbox has a
// receiver grant. A Provisioning Sandbox uses the receiver from its Create.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receiver_parent_rule(status, result)))]
pub fn workspace_receiver_parent_allowed(status: &str) -> bool {
    status == "active" || status == "provisioning"
}

// Rule — CLAUDE.md §5, Runtime identity and persistent homes. A confirmation
// authorizes Workspace effects only on the acknowledged runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receiver_handle_rule(expected, confirmed, result)))]
pub fn workspace_receiver_handle_matches(expected: &str, confirmed: &str) -> bool {
    expected == confirmed
}

// Rule — CLAUDE.md §5, The database is the only authority. The confirmed owner
// needs positive time left on its receiver lease to dispatch a mutation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receiver_lease_rule(now_to_deadline, result)))]
pub fn workspace_receiver_lease_live(now_to_deadline: Ordering) -> bool {
    matches!(now_to_deadline, Ordering::Less)
}
