//! The original private profiles and reserved Workspace identify lifecycle bootstrap.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_bootstrap_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct BootstrapWorkspace<'a> {
    pub profile_slot: Option<u16>,
    pub parent: &'a str,
    pub profile: (&'a str, u32),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Eq, PartialEq)]
pub enum BootstrapWorkspaceSelection {
    Missing,
    Conflict,
    Exact(usize),
}

// Rule — The Sandbox must retain the admitted operation and both exact profile revisions, with one Workspace profile only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_bootstrap_profile_rule(origin, operation, profile, expected_profile, workspaces, expected_workspace, result)))]
pub fn lifecycle_bootstrap_profile(
    origin: Option<&str>,
    operation: &str,
    profile: (&str, u32),
    expected_profile: (&str, u32),
    workspaces: &[(&str, u32)],
    expected_workspace: (&str, u32),
) -> bool {
    let Some(origin) = origin else {
        return false;
    };
    workspaces.len() == 1
        && origin == operation
        && profile.0 == expected_profile.0
        && profile.1 == expected_profile.1
        && workspaces[0].0 == expected_workspace.0
        && workspaces[0].1 == expected_workspace.1
}

// Rule — Recover the unique slot-zero Workspace if its parent and pinned profile match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_bootstrap_workspace_rule(page, parent, profile, result)))]
pub fn lifecycle_bootstrap_workspace(
    page: &[BootstrapWorkspace<'_>],
    parent: &str,
    profile: (&str, u32),
) -> BootstrapWorkspaceSelection {
    let mut index = 0;
    let mut candidate: Option<usize> = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= page.len(),
        candidate.is_some() ==> candidate.unwrap() < index,
        forall|i: int| 0 <= i < index ==> (page@[i].profile_slot == Some(0) <==> candidate.is_some() && candidate.unwrap() == i),
        decreases page.len() - index,
    ))]
    while index < page.len() {
        if page[index].profile_slot == Some(0) {
            if candidate.is_some() {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let earlier = candidate.unwrap() as int;
                    assert(is_bootstrap_workspace(page, earlier));
                    assert(is_bootstrap_workspace(page, index as int));
                    assert(exists|other: int| is_bootstrap_workspace(page, other)
                        && other != earlier) by {
                        assert(is_bootstrap_workspace(page, index as int) && index != earlier);
                    }
                }
                return BootstrapWorkspaceSelection::Conflict;
            }
            candidate = Some(index);
        }
        index += 1;
    }
    let Some(index) = candidate else {
        return BootstrapWorkspaceSelection::Missing;
    };
    let workspace = page[index];
    if workspace.parent != parent
        || workspace.profile.0 != profile.0
        || workspace.profile.1 != profile.1
    {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(is_bootstrap_workspace(page, index as int));
            assert(page@[index as int].parent@ != parent@ || page@[index as int].profile.0@ != profile.0@
                || page@[index as int].profile.1 != profile.1);
        }
        return BootstrapWorkspaceSelection::Conflict;
    }
    BootstrapWorkspaceSelection::Exact(index)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum BootstrapParentStatus {
    Active,
    Provisioning,
    Terminal,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum BootstrapParentLease {
    Provision,
    FencingRollback,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootstrapAdmission {
    ParentFailed,
    ReserveUnderColdCreate,
    ReadExisting,
}

// Rule — A failed parent refuses bootstrap. A current cold Create reserves through its existing lock before reading a reusable Workspace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_admission_rule(status, lease, result)))]
pub fn bootstrap_admission(
    status: BootstrapParentStatus,
    lease: BootstrapParentLease,
) -> BootstrapAdmission {
    match (status, lease) {
        (BootstrapParentStatus::Terminal, _) => BootstrapAdmission::ParentFailed,
        (BootstrapParentStatus::Provisioning, BootstrapParentLease::Provision | BootstrapParentLease::FencingRollback) => {
            BootstrapAdmission::ReserveUnderColdCreate
        }
        _ => BootstrapAdmission::ReadExisting,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BootstrapRecovery {
    AwaitRollback,
    ReadExisting,
    NotReady,
}

// Rule — After a cold reservation loses its parent, only Active makes existing Workspace evidence usable. A fenced rollback remains unavailable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures bootstrap_recovery_rule(status, lease, result)))]
pub fn bootstrap_recovery(
    status: BootstrapParentStatus,
    lease: BootstrapParentLease,
) -> BootstrapRecovery {
    match (status, lease) {
        (BootstrapParentStatus::Provisioning, BootstrapParentLease::FencingRollback) => {
            BootstrapRecovery::AwaitRollback
        }
        (BootstrapParentStatus::Active, _) => BootstrapRecovery::ReadExisting,
        _ => BootstrapRecovery::NotReady,
    }
}
