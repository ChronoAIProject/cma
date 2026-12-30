vstd::prelude::verus! {

pub open spec fn pause_cause(cause: RollbackCause) -> bool {
    cause is Deadline || cause is EffectRefused
}

pub open spec fn pending_pause_cause(requested: Option<RollbackCause>, now_ms: i64, deadline_ms: i64) -> bool {
    requested is None || (requested is Some && requested->Some_0 is Deadline && now_ms < deadline_ms)
}

pub open spec fn pause_marker_result(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_ms: i64,
    now_ms: i64,
    stored: Option<RollbackCause>,
    requested: Option<RollbackCause>,
    result: PauseMarker,
) -> bool {
    let live = now_ms < lease_until_ms;
    let executing = phase is Executing;
    match result {
        PauseMarker::Superseded => !live || executing && pending_pause_cause(requested, now_ms, deadline_ms),
        PauseMarker::InvalidCause => live && executing && requested is Some
            && !pause_cause(requested->Some_0),
        PauseMarker::CorruptCause => live && !executing
            && (stored is None || !pause_cause(stored->Some_0)),
        PauseMarker::Replay(cause) => live && !executing && stored == Some(cause) && pause_cause(cause),
        PauseMarker::Install(cause) => live && executing && requested == Some(cause)
            && pause_cause(cause) && (cause is EffectRefused || now_ms >= deadline_ms),
    }
}

} // verus!
