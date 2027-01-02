verus! {

pub open spec fn workspace_numbered_custody_agrees(
    a: Option<&ActiveOpLease>, b: Option<&ActiveOpLease>,
) -> bool {
    match (a,b) {
        (Some(before), Some(after)) => {
            let x = cma_sandbox_domain::lease::lease_facts(before);
            let y = cma_sandbox_domain::lease::lease_facts(after);
            (x.0, x.1, x.2, x.4, x.6, x.7) == (y.0, y.1, y.2, y.4, y.6, y.7)
        },
        _ => a is None && b is None,
    }
}

pub open spec fn workspace_parent_authority_drift(
    original: WorkspaceParentAuthority<'_>, current: WorkspaceParentAuthority<'_>,
) -> bool {
    let a = original.witness;
    let b = current.witness;
    a.sandbox_id@ == b.sandbox_id@ && (
        a.owner@ != b.owner@ || a.status != b.status
        || a.credential_generation != b.credential_generation
        || a.runtime_high_water != b.runtime_high_water
        || crate::workspace::parent::workspace_runtime_witness_view(a.runtime) != crate::workspace::parent::workspace_runtime_witness_view(b.runtime)
        || !workspace_numbered_custody_agrees(original.lease, current.lease)
    )
}

pub open spec fn workspace_parent_authority_result(
    original: WorkspaceParentAuthority<'_>, current: WorkspaceParentAuthority<'_>, changed: bool,
) -> bool {
    changed <==> workspace_parent_authority_drift(original, current)
}

pub open spec fn workspace_parent_entry_changed(
    entry: Option<WorkspaceParentAuthority<'_>>, current: WorkspaceParentAuthority<'_>,
) -> bool {
    entry matches Some(original) && workspace_parent_authority_drift(original, current)
}

pub open spec fn workspace_parent_fold_result(
    originals: Seq<Option<WorkspaceParentAuthority<'_>>>, current: WorkspaceParentAuthority<'_>, changed: bool,
) -> bool {
    changed <==> exists|i: int| 0 <= i < originals.len()
        && workspace_parent_entry_changed(#[trigger] originals[i], current)
}

}
