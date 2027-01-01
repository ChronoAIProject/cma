use crate::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("hierarchy_selection_spec.rs");

/// Count each retained child of the selected Sandbox once, regardless of status.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hierarchy_count_rule(parent, selected, count, result)))]
pub fn count_hierarchy_child(parent: &str, selected: &str, count: u64) -> u64 {
    if parent == selected {
        count.saturating_add(1)
    } else {
        count
    }
}

/// Historical inventory includes retired Sandboxes unless the caller excludes them.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hierarchy_status_rule(status, requested, exclude_retired, result)))]
pub fn hierarchy_status_matches(
    status: SandboxStatus,
    requested: Option<SandboxStatus>,
    exclude_retired: bool,
) -> bool {
    if exclude_retired && matches!(status, SandboxStatus::Retired) {
        return false;
    }
    use SandboxStatus::*;
    match requested {
        None => true,
        Some(expected) => matches!(
            (status, expected),
            (Provisioning, Provisioning)
                | (Active, Active)
                | (Pausing, Pausing)
                | (Paused, Paused)
                | (Reviving, Reviving)
                | (Rotating, Rotating)
                | (Retiring, Retiring)
                | (Failed, Failed)
                | (Retired, Retired)
        ),
    }
}

/// Scope by owner and status before the caller inspects the resource policy.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hierarchy_owner_row_rule(owner, requested_owner, status, requested_status, exclude_retired, result)))]
pub fn hierarchy_owner_row_matches(
    owner: &str,
    requested_owner: &str,
    status: SandboxStatus,
    requested_status: Option<SandboxStatus>,
    exclude_retired: bool,
) -> bool {
    owner == requested_owner && hierarchy_status_matches(status, requested_status, exclude_retired)
}
