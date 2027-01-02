use crate::workspaces::rules::{cell_matches, StoredCell};
verus! {

pub open spec fn removal_request_rule(
    owner: &str, caller: &str, status: WorkspaceStatus, claim_matches: Option<bool>, request: RemovalRequest,
) -> bool {
    &&& (request is Unknown <==> owner@ != caller@)
    &&& (request is Superseded <==> owner@ == caller@ && claim_matches is Some
        && !(status is Removing && claim_matches == Some(true)))
    &&& (request is Removed <==> owner@ == caller@ && claim_matches is None && status is Removed)
    &&& (request is Continues <==> owner@ == caller@ && status is Removing && claim_matches != Some(false))
}

pub open spec fn removal_runtime_rule(request: RemovalRequest, parent: Option<&str>, left: bool) -> bool {
    left <==> request is Continues && match parent {
        Some(status) => status@ != "paused"@ && status@ != "retired"@,
        None => true,
    }
}

pub open spec fn removal_parent_rule(parent: RemovalParent<'_>, owner: &str, accepted: bool) -> bool {
    accepted <==> {
        &&& parent.owner@ == owner@
        &&& parent.capture is None
        &&& !(parent.status is Pausing)
        &&& !(parent.status is Rotating)
    }
}

pub open spec fn removal_children_rule(request: RemovalRequest, matches_admitted: bool, kept: bool) -> bool {
    kept <==> (request is Continues ==> matches_admitted)
}

pub open spec fn removal_retired_rule(
    status: SandboxStatus, children_final: bool, parent: RetiredParent<'_>, closed: bool,
) -> bool {
    closed <==> (status is Retired ==> {
        &&& children_final
        &&& parent.retired_at is Some
        &&& parent.runtime is None
        &&& parent.operation is None
        &&& parent.reserved is None
        &&& !parent.archive_pending
        &&& parent.valid
    })
}

pub open spec fn removal_route_rule(
    request: RemovalRequest, status: SandboxStatus, pause_fence: Option<u64>, children_settle: bool, route: RemovalRoute,
) -> bool {
    match route {
        RemovalRoute::Runtime => !(status is Paused) && !(status is Retired),
        RemovalRoute::Retired => status is Retired,
        RemovalRoute::Offline(fence) => status is Paused && children_settle && pause_fence == Some(fence),
        RemovalRoute::Waits => status is Paused && !(pause_fence is Some && children_settle) && request is Continues,
        RemovalRoute::Paused => status is Paused && !(pause_fence is Some && children_settle) && !(request is Continues),
    }
}

pub open spec fn removal_lease_rule(
    request: RemovalRequest, route: RemovalRoute, children_final: bool, phase: Option<OpExecPhase>, waits: bool,
) -> bool {
    waits <==> request is Continues && match phase {
        None => true,
        Some(phase) => route is Offline && !children_final && !(phase is Executing),
    }
}

pub open spec fn offline_gates_rule(route: RemovalRoute, gated: bool) -> bool {
    !gated <==> route is Runtime || route is Retired || route is Waits || route is Paused
}

/// A stored Workspace: the value under each compared term and the names of all its fields.
pub struct StoredRemoval {
    pub cell: spec_fn(RemovalLockTerm) -> StoredCell,
    pub fields: Set<Seq<char>>,
}

pub open spec fn removal_term_holds(term: RemovalLockTerm, row: StoredRemoval, observed: spec_fn(RemovalLockTerm) -> int) -> bool {
    match term {
        RemovalLockTerm::Absent(field) => !row.fields.contains(field@),
        _ => cell_matches((row.cell)(term), observed(term)),
    }
}

/// What the query with these terms answers for a stored Workspace.
pub open spec fn removal_selected(
    terms: [RemovalLockTerm; 7], row: StoredRemoval, observed: spec_fn(RemovalLockTerm) -> int,
) -> bool {
    &&& removal_term_holds(terms@[0], row, observed)
    &&& removal_term_holds(terms@[1], row, observed)
    &&& removal_term_holds(terms@[2], row, observed)
    &&& removal_term_holds(terms@[3], row, observed)
    &&& removal_term_holds(terms@[4], row, observed)
    &&& removal_term_holds(terms@[5], row, observed)
    &&& removal_term_holds(terms@[6], row, observed)
}

/// Exactly the stored Workspaces that agree with the observed one and have neither cleanup.
pub open spec fn removal_lock_rule(terms: [RemovalLockTerm; 7]) -> bool {
    forall |row: StoredRemoval, observed: spec_fn(RemovalLockTerm) -> int|
        #[trigger] removal_selected(terms, row, observed) <==> {
            &&& cell_matches((row.cell)(RemovalLockTerm::Id), observed(RemovalLockTerm::Id))
            &&& cell_matches((row.cell)(RemovalLockTerm::Sandbox), observed(RemovalLockTerm::Sandbox))
            &&& cell_matches((row.cell)(RemovalLockTerm::Owner), observed(RemovalLockTerm::Owner))
            &&& cell_matches((row.cell)(RemovalLockTerm::Version), observed(RemovalLockTerm::Version))
            &&& cell_matches((row.cell)(RemovalLockTerm::Revision), observed(RemovalLockTerm::Revision))
            &&& !row.fields.contains("channel_reuse_cleanup_execution"@)
            &&& !row.fields.contains("owned_workspace_cleanup_admission_v1"@)
        }
}
}

verus! {
pub open spec fn claimed_removal_reader_result<T>(claimed: &Option<T>, selected: bool) -> bool {
    selected <==> claimed is Some
}
}
