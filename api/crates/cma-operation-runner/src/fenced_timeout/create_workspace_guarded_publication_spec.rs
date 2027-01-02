verus! {

pub open spec fn workspace_publication_runtime_equal(before: Option<&RuntimeBinding>, after: Option<&RuntimeBinding>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(before) == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(after),
        _ => before is None && after is None,
    }
}

pub open spec fn workspace_locked_publication_parent_result(
    expected: WorkspacePublicationParent<'_>, observed: WorkspacePublicationParent<'_>, home_equal: bool, allowed: bool,
) -> bool {
    allowed <==> (expected.owner@, expected.status, expected.credential_generation, expected.runtime_high_water)
        == (observed.owner@, observed.status, observed.credential_generation, observed.runtime_high_water)
        && workspace_publication_runtime_equal(expected.runtime, observed.runtime)
        && home_equal && !observed.capturing && !observed.archive_pending
}

pub open spec fn workspace_rollback_fence_result(status: WorkspaceStatus, lease: &ActiveOpLease, plan: Option<WorkspaceRollbackFence<'_>>) -> bool {
    let fields = cma_sandbox_domain::lease::lease_facts(lease);
    let create = status is Preparing && fields.1 is CreateWorkspace;
    let remove = status is Removing && fields.1 is RemoveWorkspace;
    &&& (plan is Some <==> fields.7 is Executing && (create || remove))
    &&& (plan matches Some(p) ==> {
        &&& (create ==> (p.status@, p.kind@) == ("preparing"@, "create_workspace"@))
        &&& (remove ==> (p.status@, p.kind@) == ("removing"@, "remove_workspace"@))
        &&& (p.operation@, p.member@, p.fence, p.deadline_at_ms) == (fields.0, fields.4, fields.2, fields.6)
        &&& (p.phase@, p.rollback_phase@, p.deadline_comparison@) == ("executing"@, "fencing_rollback"@, "$lte"@)
    })
}

pub open spec fn workspace_rollback_write_result(matched: u64, action: WorkspaceRollbackWrite) -> bool {
    (action is Applied <==> matched == 1) && (action is InspectMiss <==> matched != 1)
}

pub open spec fn workspace_fence_miss_result(observed: WorkspaceFenceObservation, action: WorkspaceFenceMiss) -> bool {
    (action is Stale <==> observed is Stale) && (action is Superseded <==> !(observed is Stale))
}

}
