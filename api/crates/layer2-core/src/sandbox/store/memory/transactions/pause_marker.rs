use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_sandbox_domain::lease::OpExecPhase;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_marker_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum PauseMarker {
    Superseded,
    InvalidCause,
    CorruptCause,
    Replay(RollbackCause),
    Install(RollbackCause),
}

/// Replay the first Pause cause or mark rollback under the current write lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_marker_result(phase, lease_until_ms, deadline_ms, now_ms, stored, requested, result)))]
pub fn pause_marker(
    phase: OpExecPhase,
    lease_until_ms: i64,
    deadline_ms: i64,
    now_ms: i64,
    stored: Option<RollbackCause>,
    requested: Option<RollbackCause>,
) -> PauseMarker {
    if now_ms >= lease_until_ms {
        return PauseMarker::Superseded;
    }
    if matches!(phase, OpExecPhase::FencingRollback) {
        return match stored {
            Some(cause @ (RollbackCause::Deadline | RollbackCause::EffectRefused)) => {
                PauseMarker::Replay(cause)
            }
            _ => PauseMarker::CorruptCause,
        };
    }
    match requested {
        None => PauseMarker::Superseded,
        Some(RollbackCause::CreateCredentialExpiry) => PauseMarker::InvalidCause,
        Some(RollbackCause::Deadline) if now_ms < deadline_ms => PauseMarker::Superseded,
        Some(cause) => PauseMarker::Install(cause),
    }
}

#[cfg(test)]
#[test]
fn pause_marker_respects_expiry_deadline_and_first_cause() {
    use OpExecPhase::*;
    use RollbackCause::*;

    assert_eq!(
        pause_marker(Executing, 20, 15, 14, None, Some(Deadline)),
        PauseMarker::Superseded
    );
    assert_eq!(
        pause_marker(Executing, 20, 15, 15, None, Some(Deadline)),
        PauseMarker::Install(Deadline)
    );
    assert_eq!(
        pause_marker(
            FencingRollback,
            20,
            15,
            19,
            Some(EffectRefused),
            Some(Deadline)
        ),
        PauseMarker::Replay(EffectRefused)
    );
    assert_eq!(
        pause_marker(FencingRollback, 20, 15, 20, Some(EffectRefused), None),
        PauseMarker::Superseded
    );
    assert_eq!(
        pause_marker(FencingRollback, 20, 15, 19, None, Some(Deadline)),
        PauseMarker::CorruptCause
    );
    assert_eq!(
        pause_marker(Executing, 20, 15, 19, None, Some(CreateCredentialExpiry)),
        PauseMarker::InvalidCause
    );
}
