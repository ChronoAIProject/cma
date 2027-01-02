verus! {

pub open spec fn workspace_publication_runtime_equal(before: Option<&RuntimeBinding>, after: Option<&RuntimeBinding>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(before) == cma_sandbox_domain::runtime_binding::exact_runtime_binding_fields(after),
        _ => before is None && after is None,
    }
}

pub open spec fn workspace_publication_parent_identity(expected: WorkspacePublicationParent<'_>, observed: WorkspacePublicationParent<'_>) -> bool {
    (expected.owner@, expected.status, expected.credential_generation) == (observed.owner@, observed.status, observed.credential_generation)
        && workspace_publication_runtime_equal(expected.runtime, observed.runtime)
}

#[verifier::prophetic]
pub open spec fn workspace_home_comparison_bound<H,F: FnOnce(H,H) -> bool>(expected: WorkspacePublicationParent<'_>, observed: WorkspacePublicationParent<'_>, expected_home: H, observed_home: H, same_home: F) -> bool {
    workspace_publication_parent_identity(expected, observed) ==> {
        let pair = (expected_home, observed_home);
        &&& same_home.requires(pair)
        &&& forall|first: bool,second: bool| #[trigger] same_home.ensures(pair,first) && #[trigger] same_home.ensures(pair,second) ==> first == second
    }
}

#[verifier::prophetic]
pub open spec fn workspace_locked_publication_parent_result<H,F: FnOnce(H,H) -> bool>(
    expected: WorkspacePublicationParent<'_>, observed: WorkspacePublicationParent<'_>, expected_home: H, observed_home: H, same_home: F, allowed: bool,
) -> bool {
    let home_equal = exists|answer: bool| #[trigger] same_home.ensures((expected_home,observed_home),answer) && answer;
    &&& (workspace_publication_parent_identity(expected, observed) ==>
        (exists|answer: bool| #[trigger] same_home.ensures((expected_home, observed_home), answer)))
    &&& (allowed <==> workspace_publication_parent_identity(expected,observed)
        && home_equal && expected.runtime_high_water == observed.runtime_high_water
        && !observed.capturing && !observed.archive_pending)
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
