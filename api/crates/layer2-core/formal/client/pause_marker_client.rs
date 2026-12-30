use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::lease::OpExecPhase;
use layer2_core::sandbox::store::pause_marker::{pause_marker, PauseMarker};

verus! {

pub fn check_pause_marker(until: i64, deadline: i64, now: i64, cause: Option<RollbackCause>) {
    let actual = pause_marker(OpExecPhase::Executing, until, deadline, now, None, cause);
    if let PauseMarker::Install(installed) = actual {
        assert(now < until);
        assert(cause == Some(installed));
        assert(installed is EffectRefused || now >= deadline);
    }
    let early = pause_marker(OpExecPhase::Executing, 21, 15, 14, None, Some(RollbackCause::Deadline));
    assert(early is Superseded); // checks pause_marker_result with check_pause_marker in pause_marker_respects_expiry_deadline_and_first_cause
    let deadline = pause_marker(OpExecPhase::Executing, 21, 15, 15, None, Some(RollbackCause::Deadline));
    assert(deadline == PauseMarker::Install(RollbackCause::Deadline));
    let replay = pause_marker(OpExecPhase::FencingRollback, 21, 15, 15, Some(RollbackCause::EffectRefused), Some(RollbackCause::Deadline));
    assert(replay == PauseMarker::Replay(RollbackCause::EffectRefused));
}

} // verus!
