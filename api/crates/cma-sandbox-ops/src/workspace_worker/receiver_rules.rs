use std::cmp::Ordering;

use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("receiver_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. An Active Sandbox has a
// receiver grant. A Provisioning Sandbox uses the receiver from its Create.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_receiver_parent_rule(status, result)))]
pub fn workspace_receiver_parent_allowed(status: SandboxStatus) -> bool {
    matches!(status, SandboxStatus::Active | SandboxStatus::Provisioning)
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceOwnerEntry<T> {
    Unowned,
    Refused,
    Confirm(T),
}

// Rule — A worker without configured custody may send unowned. A configured worker must qualify its actual custody under a bootstrapped parent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_owner_entry_rule(custody, status, result)))]
pub fn workspace_owner_entry<T>(
    custody: Option<T>,
    status: SandboxStatus,
) -> WorkspaceOwnerEntry<T> {
    match custody {
        None => WorkspaceOwnerEntry::Unowned,
        Some(custody) if workspace_receiver_parent_allowed(status) => {
            WorkspaceOwnerEntry::Confirm(custody)
        }
        Some(_) => WorkspaceOwnerEntry::Refused,
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceOwnerCheck {
    Refused,
    ReadClock,
    Confirmed,
}

// Rule — Only the matching runtime may sample the lease clock, and its exact expiry already refuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_owner_check_rule(expected, confirmed, left, result)))]
pub fn workspace_owner_check(
    expected: &str,
    confirmed: &str,
    left: Option<Ordering>,
) -> WorkspaceOwnerCheck {
    if !workspace_receiver_handle_matches(expected, confirmed) {
        return WorkspaceOwnerCheck::Refused;
    }
    match left {
        None => WorkspaceOwnerCheck::ReadClock,
        Some(left) if workspace_receiver_lease_live(left) => WorkspaceOwnerCheck::Confirmed,
        Some(_) => WorkspaceOwnerCheck::Refused,
    }
}
