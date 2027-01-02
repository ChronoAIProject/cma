verus! {

pub open spec fn workspace_runtime_parent_read_result<T,E>(observed: Result<Option<T>,E>, action: WorkspaceRuntimeParentRead<T>) -> bool {
    &&& (action is StoreUnavailable <==> observed is Err)
    &&& (action is Missing <==> observed == Ok(None))
    &&& (action is Found <==> observed matches Ok(Some(_)))
    &&& (action matches WorkspaceRuntimeParentRead::Found(value) ==> observed == Ok(Some(value)))
}

pub open spec fn workspace_runtime_authority_read_result<T,E>(observed: Result<T,E>, action: WorkspaceRuntimeAuthorityRead<T>) -> bool {
    &&& (action is Expired <==> observed is Err)
    &&& (action is Current <==> observed is Ok)
    &&& (action matches WorkspaceRuntimeAuthorityRead::Current(value) ==> observed == Ok(value))
}

pub open spec fn workspace_runtime_readiness_result(
    originals: Seq<Option<WorkspaceParentAuthority<'_>>>, current: WorkspaceParentAuthority<'_>, policy: WorkspaceParentPolicy<'_>, action: WorkspaceRuntimeReadiness,
) -> bool {
    let changed = exists|i: int| 0 <= i < originals.len() && super::create_workspace_rules::workspace_parent_entry_changed(#[trigger] originals[i], current);
    let retired = super::create_workspace_runtime::workspace_parent_retired(policy);
    let inspect = policy.parent.owner@ == policy.child.owner@ && !policy.capturing && policy.parent.credential_delivered
        && (policy.parent.status is Active || super::create_workspace_runtime::workspace_bootstrap_eligible(policy,cma_sandbox_domain::workspace_bootstrap::BootstrapUse::Inspect));
    &&& (action is ParentChanged <==> changed)
    &&& (action is ParentRetired <==> !changed && retired)
    &&& (action is Inspect <==> !changed && !retired && inspect)
    &&& (action is NotReady <==> !changed && !retired && !inspect)
}

}
