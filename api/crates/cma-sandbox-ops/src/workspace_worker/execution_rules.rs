use cma_sandbox_domain::status::WorkspaceStatus;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WorkspaceExecutionRoute {
    Initialize,
    Remove,
    Conflict,
}

// Rule — The original Preparing Workspace initializes, Removing removes, and all other statuses conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_execution_route_rule(status, result)))]
pub fn workspace_execution_route(status: WorkspaceStatus) -> WorkspaceExecutionRoute {
    match status {
        WorkspaceStatus::Preparing => WorkspaceExecutionRoute::Initialize,
        WorkspaceStatus::Removing => WorkspaceExecutionRoute::Remove,
        WorkspaceStatus::Ready | WorkspaceStatus::Failed | WorkspaceStatus::Removed => {
            WorkspaceExecutionRoute::Conflict
        }
    }
}

// Rule — Count every executed Workspace and retain the earliest failed dispatch in the supplied page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_dispatch_outcomes_rule(outcomes, result)))]
pub fn workspace_dispatch_outcomes<E>(outcomes: &[Result<bool, E>]) -> (usize, Option<usize>) {
    let mut index = 0;
    let mut completed = 0;
    let mut first_error = None;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= outcomes.len(),
        completed <= index,
        completed == workspace_completed_prefix(outcomes@, index as int),
        workspace_first_dispatch_error(outcomes@, index as int, first_error),
        decreases outcomes.len() - index,
    ))]
    while index < outcomes.len() {
        let observed = &outcomes[index];
        if matches!(observed, Ok(true)) {
            completed += 1;
        }
        if matches!(observed, Err(_)) && first_error.is_none() {
            first_error = Some(index);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            reveal_with_fuel(workspace_completed_prefix, 2);
            assert(workspace_completed_prefix(outcomes@, index as int + 1)
                == workspace_completed_prefix(outcomes@, index as int) + if *observed == Ok(true) { 1nat } else { 0nat });
        }
        index += 1;
    }
    (completed, first_error)
}

// Rule — Only the original Preparing phase pins the Workspace execution policy during claim execution.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_claim_execution_pin_rule(status, result)))]
pub fn workspace_claim_pins_execution(status: WorkspaceStatus) -> bool {
    matches!(status, WorkspaceStatus::Preparing)
}
