use cma_operation_runner::fenced_timeout::RollbackCause;
use cma_operation_runner::receiver::{receiver_operation_renews, ReceiverClaim};
use cma_sandbox_domain::{
    lease::{ActiveOpLease, OpExecPhase},
    status::SandboxStatus,
};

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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PauseRollbackPublicationSource {
    StaleFence,
    Superseded,
    Replay,
    Stage,
}

/// Rule — A newer stored fence wins over status. Otherwise only Active can replay and Pausing can stage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_rollback_publication_source_rule(status, stored_fence, request_fence, result)))]
pub fn pause_rollback_publication_source(
    status: SandboxStatus,
    stored_fence: u64,
    request_fence: u64,
) -> PauseRollbackPublicationSource {
    if stored_fence > request_fence {
        return PauseRollbackPublicationSource::StaleFence;
    }
    match status {
        SandboxStatus::Active => PauseRollbackPublicationSource::Replay,
        SandboxStatus::Pausing => PauseRollbackPublicationSource::Stage,
        _ => PauseRollbackPublicationSource::Superseded,
    }
}

/// Rule — Publication can only use the cause recorded by the original rollback marker or receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_rollback_cause_matches_rule(recorded, requested, result)))]
pub fn pause_rollback_cause_matches(
    recorded: Option<RollbackCause>,
    requested: RollbackCause,
) -> bool {
    match recorded {
        Some(cause) => cause as u8 == requested as u8,
        None => false,
    }
}

// Rule — Replay or stage cancellation only for the recorded cause and a renewal of the exact requested receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures pause_cancellation_current_rule(recorded, requested, observed, claim, accepted)))]
pub fn pause_cancellation_current(
    recorded: Option<RollbackCause>,
    requested: RollbackCause,
    observed: ReceiverClaim<'_>,
    claim: ReceiverClaim<'_>,
) -> bool {
    pause_rollback_cause_matches(recorded, requested) && receiver_operation_renews(observed, claim)
}

/// Rule — The retained cohort belongs only to this operation and its original admitted fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_rollback_cohort_matches_rule(recorded, current, result)))]
pub fn pause_rollback_cohort_matches(recorded: (&str, u64), current: (&str, u64)) -> bool {
    recorded.0 == current.0 && recorded.1 == current.1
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

/// Decide marker eligibility from the actual stored lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_stored_marker_result(lease, now_ms, stored, requested, result)))]
pub fn pause_stored_marker(
    lease: &ActiveOpLease,
    now_ms: i64,
    stored: Option<RollbackCause>,
    requested: Option<RollbackCause>,
) -> PauseMarker {
    let current = lease.observe();
    pause_marker(
        current.phase,
        current.until_ms,
        current.deadline_ms,
        now_ms,
        stored,
        requested,
    )
}

/// Only the exact cancellation event can supply a cause. Preserve the first stored cause.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancellation_cause_result(observed, event, stored, result)))]
pub fn pause_cancellation_cause(
    observed: (&str, u64),
    event: (&str, u64),
    stored: Option<RollbackCause>,
) -> Option<RollbackCause> {
    if observed.0 != event.0 || observed.1 != event.1 {
        return None;
    }
    Some(match stored {
        Some(cause) => cause,
        None => RollbackCause::EffectRefused,
    })
}

/// Select the cause only from the cancellation of the exact current Pause lease.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pause_cancellation_lease_result(before, after, event, stored, result)))]
pub fn pause_cancellation_for_leases(
    before: &ActiveOpLease,
    after: &ActiveOpLease,
    event: (&str, u64),
    stored: Option<RollbackCause>,
) -> Option<RollbackCause> {
    if !after.confirms_rollback_of(before) {
        return None;
    }
    let current = after.observe();
    pause_cancellation_cause((current.id, current.fence), event, stored)
}

/// Install the confirmed rollback phase and cause in the stored fields together.
#[cfg_attr(verus_keep_ghost, verus_spec(ensures pause_marker_write_result(cause, *final(phase), *final(stored_cause))))]
pub fn install_pause_marker(
    phase: &mut OpExecPhase,
    stored_cause: &mut Option<RollbackCause>,
    cause: RollbackCause,
) {
    *phase = OpExecPhase::FencingRollback;
    *stored_cause = Some(cause);
}

#[cfg(test)]
#[test]
fn pause_cancellation_requires_cause_and_renewed_receiver() {
    use cma_operation_runner::receiver::{ReceiverIdentity, ReceiverQuiescence, ReceiverResource};
    use cma_sandbox_domain::lease::MajorOpKind;

    let mut lease = ActiveOpLease::successor(
        None, "pause".into(), MajorOpKind::PauseSandbox, "member".into(), 1_000,
    ).unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let claim = ReceiverClaim {
        sandbox: "sandbox",
        resource: ReceiverResource::Sandbox,
        target: ReceiverQuiescence::RetainedRuntime(ReceiverIdentity {
            runtime: "runtime", boot: "boot", home: "home",
        }),
        lease: &lease,
        epoch: 4,
        generation: 7,
        attempt: 1,
    };
    let cause = RollbackCause::Deadline;
    assert!(pause_cancellation_current(Some(cause), cause, claim, claim));
    assert!(!pause_cancellation_current(None, cause, claim, claim));
    assert!(!pause_cancellation_current(Some(RollbackCause::EffectRefused), cause, claim, claim));
    let moved = ReceiverClaim { epoch: 5, ..claim };
    assert!(!pause_cancellation_current(Some(cause), cause, moved, claim));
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

#[cfg(test)]
#[test]
fn pause_cancellation_matches_event_and_keeps_the_first_cause() {
    use RollbackCause::*;
    let observed = ("pause", 9);
    assert_eq!(
        pause_cancellation_cause(observed, observed, None),
        Some(EffectRefused)
    );
    assert_eq!(
        pause_cancellation_cause(observed, observed, Some(Deadline)),
        Some(Deadline)
    );
    assert_eq!(pause_cancellation_cause(observed, ("other", 9), None), None);
    assert_eq!(
        pause_cancellation_cause(observed, ("pause", 8), Some(Deadline)),
        None
    );
}

#[cfg(test)]
#[test]
fn pause_marker_write_sets_phase_and_the_selected_cause() {
    let mut phase = OpExecPhase::Executing;
    let mut cause = None;
    install_pause_marker(&mut phase, &mut cause, RollbackCause::Deadline);
    assert_eq!(phase, OpExecPhase::FencingRollback);
    assert_eq!(cause, Some(RollbackCause::Deadline));
}

#[cfg(test)]
#[test]
fn pause_cancellation_requires_exact_rollback_custody_and_event() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let active = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let mut marked = active.clone();
    marked.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        pause_cancellation_for_leases(&active, &marked, ("pause", 1), None),
        Some(RollbackCause::EffectRefused)
    );
    assert_eq!(
        pause_cancellation_for_leases(
            &active,
            &marked,
            ("pause", 1),
            Some(RollbackCause::Deadline)
        ),
        Some(RollbackCause::Deadline)
    );
    assert_eq!(
        pause_cancellation_for_leases(&active, &active, ("pause", 1), None),
        None
    );
    assert_eq!(
        pause_cancellation_for_leases(&active, &marked, ("pause", 2), None),
        None
    );

    let newer = marked.take_over("other".into(), 6_000).unwrap();
    assert_eq!(
        pause_cancellation_for_leases(&active, &newer, ("pause", 2), None),
        None
    );
}

#[cfg(test)]
#[test]
fn pause_stored_marker_uses_lease_expiry_and_original_deadline() {
    use cma_sandbox_domain::lease::MajorOpKind;

    let original = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "member".into(),
        1_000,
    )
    .unwrap();
    let mut current = original.take_over("next".into(), 31_000).unwrap();
    assert_eq!(
        pause_stored_marker(&current, 31_000, None, Some(RollbackCause::Deadline)),
        PauseMarker::Install(RollbackCause::Deadline)
    );
    current.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        pause_stored_marker(&current, 35_999, Some(RollbackCause::Deadline), None),
        PauseMarker::Replay(RollbackCause::Deadline)
    );
    assert_eq!(
        pause_stored_marker(&current, 36_000, Some(RollbackCause::Deadline), None),
        PauseMarker::Superseded
    );
}
