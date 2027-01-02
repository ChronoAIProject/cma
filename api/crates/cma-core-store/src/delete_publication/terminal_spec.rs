verus! {

pub open spec fn delete_terminal_frame_result<F>(
    revision: u64,
    sequence: u64,
    settled_at: &str,
    agent_fence: u64,
    write_fence: u64,
    operation_id: &str,
    finality: F,
    result: DeleteTerminalWrite<F>,
) -> bool {
    &&& (result is RevisionExhausted <==> revision == u64::MAX)
    &&& (result is SequenceExhausted <==> revision < u64::MAX && sequence == u64::MAX)
    &&& (result matches DeleteTerminalWrite::Publish(frame) ==>
        &&& frame.status is Deleted
        &&& frame.revision as int == revision as int + 1
        &&& frame.sequence as int == sequence as int + 1
        &&& frame.settled_at@ == settled_at@
        &&& frame.agent_fence >= agent_fence && frame.agent_fence >= write_fence
        &&& (frame.agent_fence == agent_fence || frame.agent_fence == write_fence)
        &&& frame.write_fence == write_fence
        &&& frame.operation_id@ == operation_id@
        &&& frame.finality == finality)
}

pub open spec fn delete_terminal_guard_result<L>(
    source: DeleteFinalitySource,
    target: DeleteTerminalTarget,
    lease: &L,
    write_fence: u64,
    result: DeleteTerminalGuard<L>,
) -> bool {
    &&& result.target == target
    &&& result.lease == lease
    &&& result.write_fence == write_fence
    &&& result.status is Deleting
    &&& (result.require_live_custody <==> !(source is Offline))
}

}
