verus! {

pub open spec fn delete_worker_entry_result<A>(
    expected: DeleteWorkerScope,
    observed: Option<DeleteWorkerAgent<A>>,
    requested_slot: &str,
    writer_fence: u64,
    phase: OpExecPhase,
    slot: Option<DeleteWorkerSlot>,
    result: DeleteWorkerEntry<A>,
) -> bool {
    let current = observed matches Some(row)
        && row.scope.owner@ == expected.owner@
        && row.scope.sandbox@ == expected.sandbox@
        && row.scope.workspace@ == expected.workspace@
        && row.scope.worktree@ == expected.worktree@
        && row.scope.status is Deleting && expected.status is Deleting;
    let exact_slot = slot matches Some(target)
        && target.agent@ == requested_slot@ && target.fence == writer_fence
        && phase is Executing;
    &&& (result is Superseded <==> !current)
    &&& (result is MismatchedProof <==> current && !exact_slot)
    &&& (result is Inspect <==> current && exact_slot)
    &&& (result matches DeleteWorkerEntry::Inspect { agent, slot: target } ==>
        (observed matches Some(row) && row.agent == agent) && slot == Some(target))
}

}
