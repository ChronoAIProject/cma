mod sandbox_support;

use cma_sandbox_domain::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_sandbox_domain::lifecycle_blocker::SandboxLifecycleBlocker;
use cma_sandbox_domain::provision::SandboxWorkLease;
use cma_sandbox_domain::status::SandboxStatus;
use sandbox_support::{sandbox, UPDATED};

#[test]
fn pause_and_revive_keep_the_original_blocker_precedence() {
    use SandboxLifecycleBlocker::*;

    let mut value = sandbox();
    assert_eq!(value.pause_eligibility(), Ok(()));
    assert_eq!(value.revive_eligibility(), Err(NotPaused));
    value.begin_checkpoint_capture(UPDATED.into()).unwrap();
    value.work.lease = Some(SandboxWorkLease {
        holder: "worker".into(),
        fence: 1,
        expires_at: UPDATED.into(),
    });
    value.credential.pending = value.credential.current.clone();
    assert_eq!(value.pause_eligibility(), Err(CheckpointInProgress));
    let runtime = value.runtime.take();
    assert_eq!(value.pause_eligibility(), Err(NotActive));
    value.runtime = runtime;
    value.lifecycle.checkpoint_capture = None;
    assert_eq!(value.pause_eligibility(), Err(WorkInProgress));
    assert_eq!(value.revive_eligibility(), Err(NotPaused));
    value.status = SandboxStatus::Paused;
    value.work.lease = None;
    assert_eq!(value.revive_eligibility(), Err(WorkInProgress));
    value.credential.pending = None;
    assert_eq!(value.revive_eligibility(), Ok(()));
}

#[test]
fn pause_cancellation_requires_a_live_runtime_and_an_executing_pause() {
    let mut value = sandbox();
    assert!(!value.can_cancel_pause());
    let admitted_ms =
        i64::try_from(cma_types::seconds_from_rfc3339(UPDATED).unwrap()).unwrap() * 1_000;
    let mut lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "worker".into(),
        admitted_ms,
    )
    .unwrap();
    value
        .begin_pause(UPDATED.into(), None, lease.clone())
        .unwrap();
    assert!(value.can_cancel_pause());
    lease.phase = OpExecPhase::FencingRollback;
    value.hydrate_operation_lease(Some(lease.clone()));
    assert!(!value.can_cancel_pause());
    lease.phase = OpExecPhase::Executing;
    lease.op_kind = MajorOpKind::ReviveSandbox;
    value.hydrate_operation_lease(Some(lease.clone()));
    assert!(!value.can_cancel_pause());
    lease.op_kind = MajorOpKind::PauseSandbox;
    value.hydrate_operation_lease(Some(lease));
    value.runtime = None;
    assert!(!value.can_cancel_pause());
    value.hydrate_operation_lease(None);
    assert!(!value.can_cancel_pause());
}

#[test]
fn pause_cancellation_writes_one_revision_and_preserves_the_numbered_lease() {
    let mut value = sandbox();
    let admitted_ms =
        i64::try_from(cma_types::seconds_from_rfc3339(UPDATED).unwrap()).unwrap() * 1_000;
    let mut lease = ActiveOpLease::successor(
        None,
        "pause-write".into(),
        MajorOpKind::PauseSandbox,
        "worker".into(),
        admitted_ms,
    )
    .unwrap();
    let refused = Err(cma_sandbox_domain::SandboxModelError::InvalidValue {
        field: "sandbox.pause_cancellation",
    });
    let before = value.clone();
    assert_eq!(value.request_pause_cancellation(UPDATED.into()), refused);
    assert_eq!(value, before);

    value
        .begin_pause(UPDATED.into(), None, lease.clone())
        .unwrap();
    let before = value.clone();
    assert_eq!(value.request_pause_cancellation("bad time".into()), refused);
    assert_eq!(value, before);

    let mut full = value.clone();
    full.revision = u64::MAX;
    let before_full = full.clone();
    assert_eq!(full.request_pause_cancellation("bad time".into()), refused);
    assert_eq!(full, before_full);
    assert_eq!(
        full.request_pause_cancellation(UPDATED.into()),
        Err(cma_sandbox_domain::SandboxModelError::InvalidValue {
            field: "sandbox.revision",
        })
    );
    assert_eq!(full, before_full);

    let at = "2026-01-02T03:04:06Z";
    value.request_pause_cancellation(at.into()).unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(value.operation_lease(), Some(&lease));
    assert_eq!(value.status, SandboxStatus::Pausing);
    assert_eq!(value.runtime, before.runtime);
    assert_eq!(value.lifecycle.home, before.lifecycle.home);
    assert_eq!(value.work.ready_at, at);
    assert_eq!(value.revision, before.revision + 1);
    assert_eq!(value.updated_at, at);
    let settled = value.clone();
    assert_eq!(value.request_pause_cancellation(at.into()), refused);
    assert_eq!(value, settled);
}
