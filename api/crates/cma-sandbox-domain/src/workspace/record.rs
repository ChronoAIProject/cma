//! What a stored Workspace must fulfil beside its Sandbox, and how its status changes.
use crate::execution::ProvisioningExecution;
use crate::profiles::rules::workspace_name;
use crate::sandbox_origin::valid_origin_text;
use crate::status::{sandbox_status_form, SandboxStatus, WorkspaceStatus};
use crate::worktree::record::{after, same_bytes};
use crate::worktree::SANDBOX_HOME;
use crate::SandboxModelError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("record_spec.rs");

/// The parts of a Sandbox that its Workspaces are checked against.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorkspaceParent<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub status: SandboxStatus,
}

/// The stored parts of a Workspace that its Sandbox decides about.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct WorkspaceForm<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub name: &'a str,
    pub path: &'a str,
    pub execution: Option<ProvisioningExecution>,
    /// The launch or the operation that asked for this Workspace.
    pub origin: Option<&'a str>,
    pub revision: u64,
    pub next_fence: u64,
    pub next_worktree_number: u64,
}

/// What a change of status writes into a Workspace.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceStep {
    pub status: WorkspaceStatus,
    pub revision: u64,
    pub ready: bool,
    pub removed: bool,
}

// Rule — A Workspace lies in the home of its Sandbox under its own name.
#[cfg_attr(verus_keep_ghost, verus_spec(own => ensures workspace_path_rule(path, name, own)))]
pub fn is_workspace_path(path: &str, name: &str) -> bool {
    let home = SANDBOX_HOME.as_bytes();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let own = home@ + name.spec_bytes();
        assert(own.take(home@.len() as int) =~= home@);
        assert(own.skip(home@.len() as int) =~= name.spec_bytes());
    }
    let Some(inside) = after(path.as_bytes(), home) else {
        return false;
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(path.spec_bytes().skip(home@.len() as int) =~= inside@);
    }
    same_bytes(inside, name.as_bytes())
}

/// Whether both statuses are the same.
#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures same == (left == right)))]
fn same_sandbox_status(left: SandboxStatus, right: SandboxStatus) -> bool {
    sandbox_status_form(left).0 == sandbox_status_form(right).0
}

// Rule — The execution limits are checked first. Then the launch or operation that asked for the Workspace must have a readable name.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_origin_rule(execution, origin, result)))]
pub fn workspace_origin_accepted(
    execution: Option<ProvisioningExecution>,
    origin: Option<&str>,
) -> Result<(), SandboxModelError> {
    if let Some(execution) = execution {
        let limits = execution.validate();
        if limits.is_err() {
            return limits;
        }
    }
    match origin {
        Some(id) if !valid_origin_text(id) => Err(SandboxModelError::InvalidValue {
            field: "workspace.origin",
        }),
        _ => Ok(()),
    }
}

// Rule — A Workspace belongs to its Sandbox, and the Sandbox has the asked status. Then its name, its origin, its path with its revision, and its counters are checked in this order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_accepted_rule(parent, space, asked, result)))]
pub fn workspace_accepted(
    parent: WorkspaceParent<'_>,
    space: WorkspaceForm<'_>,
    asked: SandboxStatus,
) -> Result<(), SandboxModelError> {
    if parent.sandbox != space.sandbox || parent.owner != space.owner {
        return Err(SandboxModelError::Prerequisite {
            resource: "workspace",
            detail: "sandbox lineage does not match",
        });
    }
    if !same_sandbox_status(parent.status, asked) {
        return Err(SandboxModelError::Prerequisite {
            resource: "workspace",
            detail: "sandbox is not active",
        });
    }
    if !workspace_name(space.name.as_bytes()) {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.name",
        });
    }
    let origin = workspace_origin_accepted(space.execution, space.origin);
    if origin.is_err() {
        return origin;
    }
    if !is_workspace_path(space.path, space.name) || space.revision == 0 {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.path",
        });
    }
    if space.next_fence == 0 || space.next_worktree_number == 0 {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.work",
        });
    }
    Ok(())
}

// Rule — A failure is given exactly for the status Failed. Then the change of status must be allowed, a ready Workspace needs its commit, and the revision grows by one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_step_rule(status, revision, commit, next, failure, result)))]
pub fn workspace_step<Failure>(
    status: WorkspaceStatus,
    revision: u64,
    commit: Option<&str>,
    next: WorkspaceStatus,
    failure: Option<&Failure>,
) -> Result<WorkspaceStep, SandboxModelError> {
    let failed = matches!(next, WorkspaceStatus::Failed);
    if failed != failure.is_some() {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.failed",
        });
    }
    let ready = matches!(next, WorkspaceStatus::Ready);
    let status = match status.transition(next) {
        Ok(status) => status,
        Err(error) => return Err(error),
    };
    if ready && commit.is_none() {
        return Err(SandboxModelError::InvalidValue {
            field: "workspace.resolved_commit",
        });
    }
    match revision.checked_add(1) {
        Some(revision) => Ok(WorkspaceStep {
            status,
            revision,
            ready,
            removed: matches!(next, WorkspaceStatus::Removed),
        }),
        None => Err(SandboxModelError::InvalidValue {
            field: "workspace.revision",
        }),
    }
}
