verus! {

pub open spec fn rollback_phase_result(phase: OpExecPhase, result: bool) -> bool {
    result <==> phase is FencingRollback
}

} // verus!
