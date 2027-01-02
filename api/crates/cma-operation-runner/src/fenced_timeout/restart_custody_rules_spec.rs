verus! {

pub open spec fn restart_source_result(
    current: RestartSource<'_>, accepted: RestartAcceptance<'_>, result: bool,
) -> bool {
    let stopped = accepted.stopped_runtime;
    let same_agent = (current.agent@, current.workspace@, current.sandbox@)
        == (accepted.stop_agent@, accepted.stop_workspace@, stopped.sandbox@)
        && (current.agent@, current.worktree@) == (accepted.agent@, accepted.worktree@);
    let next = current.generation matches Some(old)
        && old > 0 && accepted.next_incarnation as int == old as int + 1;
    let same_conversation = current.conversation matches Some(id) && id@ == accepted.conversation@;
    let retained = accepted.qualified_runtime matches Some(later) ==> {
        &&& (later.home@, later.sandbox@) == (stopped.home@, stopped.sandbox@)
        &&& later.generation > stopped.generation
        &&& later.boot@.len() > 0
        &&& later.boot@ != stopped.boot@
    };
    let lineage = accepted.operation@.len() > 0 && accepted.operation@ == current.operation@
        && accepted.stop_operation@.len() > 0 && accepted.stop_operation@ == accepted.predecessor@
        && 0 < accepted.stop_fence < current.original_fence <= current.write_fence;
    result <==> same_agent && lineage && retained && same_conversation && next
        && 0 < accepted.revision <= current.revision
}

pub open spec fn restart_dispatch_fence_result(
    origin: u64, writer: u64, pinned: u64, provenance: u64, result: Option<u64>,
) -> bool {
    &&& (result is Some <==> origin <= pinned <= writer && provenance == origin)
    &&& (result matches Some(fence) ==> fence == writer)
}

pub open spec fn restart_rollback_fence_result(writer: u64, result: Option<u64>) -> bool {
    &&& (result is None <==> writer == u64::MAX)
    &&& (result matches Some(fence) ==> fence as int == writer as int + 1)
}

}
