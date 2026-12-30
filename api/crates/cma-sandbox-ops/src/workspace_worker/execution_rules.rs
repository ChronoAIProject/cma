#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("execution_rules_spec.rs");

// Rule — CLAUDE.md §5, The database is the only authority. A claimed Workspace must still name the requested Workspace, parent and scoped writer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_workspace_claim_rule(requested, claimed, holder, scoped_holder, result)))]
pub fn scoped_workspace_claim_matches(
    requested: (&str, &str),
    claimed: (&str, &str),
    holder: Option<&str>,
    scoped_holder: &str,
) -> bool {
    claimed.0 == requested.0 && claimed.1 == requested.1 && holder == Some(scoped_holder)
}

// Rule — CLAUDE.md §5, The database is the only authority. Dispatch may recheck a scoped candidate only under the same member that obtained its claim.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_workspace_member_rule(claimed_by, current_member, result)))]
pub fn scoped_workspace_member_matches(claimed_by: &str, current_member: &str) -> bool {
    claimed_by == current_member
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceExecutionPin {
    Retain,
    Save(u64),
    Overflow,
}

// Rule — CLAUDE.md §5, The database is the only authority. Pin policy once, at the next Workspace revision, refusing an initial pin if the revision cannot advance.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_execution_pin_rule(already_pinned, current_revision, result)))]
pub fn workspace_execution_pin(
    already_pinned: bool,
    current_revision: u64,
) -> WorkspaceExecutionPin {
    if already_pinned {
        return WorkspaceExecutionPin::Retain;
    }
    match current_revision.checked_add(1) {
        Some(next) => WorkspaceExecutionPin::Save(next),
        None => WorkspaceExecutionPin::Overflow,
    }
}
