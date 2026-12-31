verus! {

pub open spec fn workspace_runtime_witness_view(
    runtime: Option<WorkspaceRuntimeWitness<'_>>,
) -> Option<(Option<Seq<char>>, Seq<char>, Seq<char>, Option<u64>, Seq<char>)> {
    match runtime {
        None => None,
        Some(runtime) => Some((
            match runtime.boot_id {
                None => None,
                Some(boot_id) => Some(boot_id@),
            },
            runtime.runtime_id@,
            runtime.runtime_version@,
            runtime.provision_generation,
            runtime.bound_at@,
        )),
    }
}

pub open spec fn workspace_parent_witness_result(
    original: WorkspaceParentWitness<'_>,
    observed: WorkspaceParentWitness<'_>,
    result: WorkspaceParentComparison,
) -> bool {
    let relevant = original.sandbox_id@ == observed.sandbox_id@;
    let same = original.owner@ == observed.owner@
        && original.status == observed.status
        && original.credential_generation == observed.credential_generation
        && original.runtime_high_water == observed.runtime_high_water
        && workspace_runtime_witness_view(original.runtime) == workspace_runtime_witness_view(observed.runtime);
    &&& (result is Unrelated <==> !relevant)
    &&& (result is Changed <==> relevant && !same)
    &&& (result is CheckOperation <==> relevant && same)
}

}
