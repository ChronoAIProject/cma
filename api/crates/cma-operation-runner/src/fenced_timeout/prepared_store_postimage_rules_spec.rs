verus! {

pub open spec fn prepared_child_fence_result(
    lease: u64, accepted: u64, next: u64, plan: Option<PreparedChildFence>,
) -> bool {
    &&& (plan is Some <==> (lease < i64::MAX as u64 && accepted < i64::MAX as u64))
    &&& (plan matches Some(fences) ==> {
        &&& fences.receiver >= lease
        &&& fences.receiver >= accepted
        &&& (fences.receiver == lease || fences.receiver == accepted)
        &&& fences.next as int > fences.receiver as int
        &&& fences.next >= next
        &&& (fences.next == next || fences.next as int == fences.receiver as int + 1)
    })
}

pub open spec fn prepared_ready_sequence_result(
    last: u64, plan: Option<PreparedReadySequence>,
) -> bool {
    &&& (plan is Some <==> last as int + 2 <= u64::MAX as int)
    &&& (plan matches Some(sequences) ==>
        sequences.opened as int == last as int + 1
            && sequences.ready as int == last as int + 2)
}

pub open spec fn prepared_workspace_authority_result(
    operation: &str, expected: &str, kind: MajorOpKind, fence: u64, origin: u64,
    predecessor: u64, phase: OpExecPhase, matches: bool,
) -> bool {
    matches <==> (kind is CreateWorkspace && phase is Executing
        && (operation@, fence, origin) == (expected@, predecessor, predecessor))
}

pub open spec fn prepared_startup_receipt_result<M, R>(
    source: PreparedStartupSource<M>, pending: bool, receipt: Option<R>, result: Option<Option<R>>,
) -> bool {
    let forward_disagrees = source matches PreparedStartupSource::Publication(message)
        && (message is Some) != pending;
    &&& (result is Some <==> (!forward_disagrees && (receipt is Some) == pending))
    &&& (result matches Some(original) ==> original == receipt)
}

}
