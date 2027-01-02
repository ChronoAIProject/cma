//! Choose the exact lineage writes for a numbered Agent control.

use cma_sandbox_domain::{lease::MajorOpKind, status::WorkspaceStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("control_lineage_rules_spec.rs");

// Rule — Give the six top-level fields that show an earlier runtime effect was possible.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures control_effect_fields_result(result)))]
pub fn control_effect_fields() -> [&'static str; 6] {
    [
        "startup_open_payload",
        "startup_open_provenance",
        "startup_ready_receipt",
        "startup_purge_reservation",
        "startup_failure_receipt",
        "owner_stop_acknowledgement",
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct LineageParent<'a> {
    pub id: &'a str,
    pub revision: u64,
}

/// Exact identities and revisions from the already-read Agent and parent rows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ControlLineage<'a> {
    pub operation: &'a str,
    pub incumbent: Option<(MajorOpKind, &'a str)>,
    pub agent: &'a str,
    pub owner: &'a str,
    pub agent_workspace: &'a str,
    pub agent_sandbox: &'a str,
    pub worktree: LineageParent<'a>,
    pub workspace: LineageParent<'a>,
    pub sandbox: LineageParent<'a>,
    pub workspace_status: WorkspaceStatus,
    pub local_claim: bool,
    pub excludes_parent_cleanup: bool,
}

/// The result already returned by each read or write.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ControlLineageProgress {
    pub undispatched: Option<bool>,
    pub worktree_matches: Option<u64>,
    pub workspace_matches: Option<u64>,
    pub sandbox_matches: Option<u64>,
}

/// Every condition supplied by the numbered control when it marks a parent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineageParentFilter<'a> {
    Worktree {
        id: &'a str,
        workspace: &'a str,
        sandbox: &'a str,
        agent: &'a str,
    },
    Workspace {
        id: &'a str,
        sandbox: &'a str,
        status: Option<WorkspaceStatus>,
        exclude_cleanup: bool,
    },
    Sandbox {
        id: &'a str,
        exclude_cleanup: bool,
    },
}

/// The next lineage write, the required permission read, or the final result.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlLineageStep<'a> {
    CheckUndispatched,
    Mark {
        filter: LineageParentFilter<'a>,
        owner: &'a str,
        revision: i64,
        operation: &'a str,
        advance_sequence: i64,
    },
    Fenced,
    Conflict,
}

// Rule — Require the exact Stop permission when applicable, then mark Worktree, Workspace,
// and Sandbox in that order. Every write must use the observed revision and match one row.
#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures control_lineage_step_result(input, observed, step)))]
pub fn control_lineage_step<'a>(
    input: &ControlLineage<'a>,
    observed: &ControlLineageProgress,
) -> ControlLineageStep<'a> {
    use ControlLineageStep::*;

    let stopping =
        matches!(input.incumbent, Some((MajorOpKind::StopAgent, id)) if id == input.operation);
    if stopping {
        match control_stop_workspace(
            input.workspace_status,
            input.local_claim,
            observed.undispatched,
        ) {
            StopWorkspacePermit::CheckUndispatched => return CheckUndispatched,
            StopWorkspacePermit::Refused => return Conflict,
            StopWorkspacePermit::Allowed => {}
        }
    }

    if input.worktree.revision > i64::MAX as u64 {
        return Conflict;
    }
    let revision = input.worktree.revision as i64;
    match observed.worktree_matches {
        None => {
            return Mark {
                filter: LineageParentFilter::Worktree {
                    id: input.worktree.id,
                    workspace: input.agent_workspace,
                    sandbox: input.agent_sandbox,
                    agent: input.agent,
                },
                owner: input.owner,
                revision,
                operation: input.operation,
                advance_sequence: 1,
            }
        }
        Some(1) => {}
        Some(_) => return Conflict,
    }

    if input.workspace.revision > i64::MAX as u64 {
        return Conflict;
    }
    let revision = input.workspace.revision as i64;
    match observed.workspace_matches {
        None => {
            return Mark {
                filter: LineageParentFilter::Workspace {
                    id: input.workspace.id,
                    sandbox: input.agent_sandbox,
                    status: if stopping {
                        Some(input.workspace_status)
                    } else {
                        None
                    },
                    exclude_cleanup: input.excludes_parent_cleanup,
                },
                owner: input.owner,
                revision,
                operation: input.operation,
                advance_sequence: 1,
            }
        }
        Some(1) => {}
        Some(_) => return Conflict,
    }

    if input.sandbox.revision > i64::MAX as u64 {
        return Conflict;
    }
    let revision = input.sandbox.revision as i64;
    match observed.sandbox_matches {
        None => Mark {
            filter: LineageParentFilter::Sandbox {
                id: input.sandbox.id,
                exclude_cleanup: input.excludes_parent_cleanup,
            },
            owner: input.owner,
            revision,
            operation: input.operation,
            advance_sequence: 1,
        },
        Some(1) => Fenced,
        Some(_) => Conflict,
    }
}

/// The exact workspace condition needed to fence a Stop claim.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopWorkspacePermit {
    CheckUndispatched,
    Allowed,
    Refused,
}

// Rule — Ready and Removing Workspaces permit Stop. A Preparing Workspace permits it
// only under a local claim with exact evidence that the Agent was never dispatched.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    control_stop_workspace_result(status, local_claim, undispatched, result),
))]
pub fn control_stop_workspace(
    status: WorkspaceStatus,
    local_claim: bool,
    undispatched: Option<bool>,
) -> StopWorkspacePermit {
    use StopWorkspacePermit::*;

    if matches!(status, WorkspaceStatus::Ready | WorkspaceStatus::Removing) {
        Allowed
    } else if local_claim && matches!(status, WorkspaceStatus::Preparing) {
        match undispatched {
            None => CheckUndispatched,
            Some(true) => Allowed,
            Some(false) => Refused,
        }
    } else {
        Refused
    }
}
