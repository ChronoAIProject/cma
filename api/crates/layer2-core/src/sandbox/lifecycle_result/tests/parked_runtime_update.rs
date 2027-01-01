use crate::sandbox::SandboxInterruptionCause;
use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::runtime_update_lifecycle_tests::{admit, provision, successor};
use crate::sandbox::runtime_update_test_support::native;
use crate::sandbox::TypedFailure;

const HOLDER: &str = "runtime-update-test";
const NOW: &str = lifecycle_test_support::NOW;

fn parked(paused: bool) -> Sandbox {
    let mut value = native();
    value
        .request_runtime_update("image-v2".into(), false, NOW.into())
        .unwrap();
    let lease = successor(&value, MajorOpKind::UpdateSandboxImage);
    value
        .begin_image_rotation("image-v2".into(), NOW.into(), lease.clone())
        .unwrap();
    let before = value.clone();
    value
        .park_failed_runtime_update(
            TypedFailure {
                class: "terminal_validation".into(),
                detail: "Synthetic refusal".into(),
            },
            &lease,
            NOW.into(),
        )
        .unwrap();
    let rollback = value.in_flight_operation().unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_id, lease.op_id);
    assert_eq!(rollback.op_fence, lease.op_fence);
    assert_eq!(rollback.deadline_at_ms, lease.deadline_at_ms);
    assert_eq!(value.lifecycle.home, before.lifecycle.home);
    assert_eq!(value.runtime, before.runtime);
    assert!(value.work.lease.is_none());
    // Model the rollback worker's settled result with the original numbered lease.
    if paused {
        value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    } else {
        value.lifecycle.home_recovery = None;
    }
    value
        .transition(
            if paused {
                SandboxStatus::Paused
            } else {
                SandboxStatus::Active
            },
            NOW.into(),
            None,
        )
        .unwrap();
    assert!(value.in_flight_operation().is_none());
    value.validate().unwrap();
    value
}

#[test]
fn parked_runtime_update_result_preserves_admission_and_storage_for_both_rollback_outcomes() {
    for revive in [false, true] {
        let sandbox = parked(revive);
        let bytes = serde_json::to_vec(&sandbox).unwrap();
        let admission = sandbox.operation_lease().unwrap();
        for elapsed in [0, 89, 90, 960] {
            let result =
                SandboxLifecycleResult::observe(&sandbox, None, at(elapsed), false).unwrap();
            assert_eq!(result.state, SandboxLifecycleResultState::Failed);
            assert_eq!(result.code, Some("runtime_update_parked"));
            assert!(!result.continuing);
            assert!(result.retry_after_seconds.is_none());
            assert_eq!(
                result.operation_id.as_deref(),
                Some(admission.op_id.as_str())
            );
            assert_eq!(result.started_at.as_deref(), Some(NOW));
            assert_eq!(result.result_due_at, Some(crate::rfc3339_at(at(90))));
            assert_eq!(result.actions, vec![SandboxLifecycleAction::Observe]);
        }
        assert_eq!(serde_json::to_vec(&sandbox).unwrap(), bytes);
        let mut restored: Sandbox = serde_json::from_slice(&bytes).unwrap();
        restored.hydrate_operation_lease(sandbox.operation_lease().cloned());
        restored.lifecycle.rollback_image = sandbox.lifecycle.rollback_image.clone();
        assert_eq!(restored, sandbox);
        let old: predecessor::PredecessorLifecycle =
            serde_json::from_value(serde_json::to_value(&sandbox.lifecycle).unwrap()).unwrap();
        assert_eq!(
            serde_json::to_value(old).unwrap(),
            serde_json::to_value(&sandbox.lifecycle).unwrap()
        );
    }
}

#[test]
fn parked_runtime_update_replay_cannot_renew_or_retarget_rollback_authority() {
    for revive in [false, true] {
        let mut sandbox = parked(revive);
        let before = sandbox.clone();
        for target in ["image-v2", "image-v3"] {
            assert!(sandbox
                .request_runtime_update(target.into(), false, NOW.into())
                .is_err());
            assert_eq!(sandbox, before);
        }
        let result = SandboxLifecycleResult::observe(&sandbox, None, at(90), false).unwrap();
        assert_eq!(result.state, SandboxLifecycleResultState::Failed);
        assert_eq!(result.code, Some("runtime_update_parked"));
        assert!(!result.continuing);
        assert_eq!(
            sandbox.runtime_update_request().unwrap().target_version,
            "image-v2"
        );
    }
}

#[test]
fn parked_runtime_update_requires_current_admission_and_stopped_work() {
    let changes: [fn(&mut Sandbox); 9] = [
        |s| s.lifecycle.runtime_update.as_mut().unwrap().request = None,
        |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .failure = None
        },
        |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .started_at = None
        },
        |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .completed_at = Some(NOW.into())
        },
        |s| {
            let mut lease = s.operation_lease().unwrap().clone();
            lease.op_kind = MajorOpKind::ReviveSandbox;
            s.hydrate_operation_lease(Some(lease));
        },
        |s| {
            s.lifecycle
                .runtime_update
                .as_mut()
                .unwrap()
                .request
                .as_mut()
                .unwrap()
                .started_at = Some(crate::rfc3339_at(at(1)))
        },
        |s| {
            let lease = ActiveOpLease::successor(
                s.operation_lease(),
                "resumed-update".into(),
                MajorOpKind::UpdateSandboxImage,
                HOLDER.into(),
                i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000,
            )
            .unwrap();
            s.status = SandboxStatus::Rotating;
            s.hydrate_operation_lease(Some(lease));
        },
        |s| {
            let mut lease = s.operation_lease().unwrap().clone();
            lease.phase = OpExecPhase::Executing;
            s.hydrate_operation_lease(Some(lease));
        },
        |s| s.status = SandboxStatus::Rotating,
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut sandbox = parked(false);
        change(&mut sandbox);
        assert_ne!(
            SandboxLifecycleResult::observe(&sandbox, None, at(960), false).and_then(|r| r.code),
            Some("runtime_update_parked"),
            "case {i}"
        );
    }
    let mut sandbox = parked(false);
    sandbox.hydrate_operation_lease(None);
    assert!(SandboxLifecycleResult::observe(&sandbox, None, at(960), false).is_none());
    let mut sandbox = parked(true);
    sandbox
        .lifecycle
        .runtime_update
        .as_mut()
        .unwrap()
        .request
        .as_mut()
        .unwrap()
        .started_at = Some(crate::rfc3339_at(at(0) - Duration::from_secs(1)));
    assert!(!crate::sandbox::runtime_update_parked(&sandbox));
}

#[test]
fn parked_runtime_update_keeps_retirement_and_aggregate_failure_precedence() {
    let mut sandbox = parked(false);
    let result = SandboxLifecycleResult::observe(&sandbox, None, at(960), true).unwrap();
    assert!(result.actions.contains(&SandboxLifecycleAction::Retire));
    let retirement = successor(&sandbox, MajorOpKind::RetireSandbox);
    sandbox.begin_retirement(NOW.into(), retirement).unwrap();
    let result = SandboxLifecycleResult::observe(&sandbox, Some(NOW), at(960), true).unwrap();
    assert_eq!(result.code, Some("lifecycle_wait_exceeded"));
    assert!(result.continuing);
    let mut sandbox = parked(false);
    sandbox.status = SandboxStatus::Failed;
    assert_eq!(
        SandboxLifecycleResult::observe(&sandbox, None, at(960), false)
            .unwrap()
            .code,
        Some("lifecycle_failed_admission_unavailable")
    );
}

#[test]
fn runtime_loss_preserves_update_custody_and_recognizes_legacy_parked_rows() {
    let lost_at = crate::rfc3339_at(at(60));
    for retained_home in [false, true] {
        let mut before = if retained_home {
            let mut value = native();
            admit(&mut value);
            value
        } else {
            let mut value = lifecycle_test_support::sandbox();
            value.lifecycle.checkpoints.latest = Some(lifecycle_test_support::checkpoint(1, NOW));
            // Preserve the historical request without granting archive-only
            // storage the retained Home custody needed to admit an update.
            value.lifecycle.runtime_update = native_rotation_request();
            value
        };
        before.validate().unwrap();
        let mut recovered = before.clone();
        recovered
            .recover_runtime_loss_with_cause(
                &[],
                retained_home,
                SandboxInterruptionCause::RuntimeUnavailable,
                lost_at.clone(),
            )
            .unwrap();
        assert_eq!(recovered.lifecycle.home, before.lifecycle.home);
        assert_eq!(
            recovered.lifecycle.checkpoints,
            before.lifecycle.checkpoints
        );
        if !retained_home {
            assert_eq!(recovered.status, SandboxStatus::Failed);
            assert_eq!(recovered.failure.as_ref().unwrap().class, "runtime_lost");
            assert!(recovered.in_flight_operation().is_none());
            assert_eq!(recovered.operation_lease(), before.operation_lease());
            assert_eq!(
                recovered.runtime_update_request(),
                before.runtime_update_request()
            );
            continue;
        }
        assert_eq!(
            recovered
                .runtime_update_request()
                .unwrap()
                .started_at
                .as_deref(),
            Some(NOW)
        );
        let original = before.in_flight_operation().unwrap();
        let resumed = recovered.in_flight_operation().unwrap();
        assert_eq!(resumed.op_id, original.op_id);
        assert_eq!(resumed.originating_fence(), original.originating_fence());
        assert_eq!(resumed.deadline_at_ms, original.deadline_at_ms);
        assert_eq!(
            resumed.effect_keys(recovered.id.as_str()),
            original.effect_keys(recovered.id.as_str())
        );
        assert!(resumed.op_fence > original.op_fence);
        assert_eq!(resumed.op_kind, MajorOpKind::UpdateSandboxImage);
        assert_eq!(resumed.phase, OpExecPhase::Executing);
        let result = SandboxLifecycleResult::observe(&recovered, None, at(60), false).unwrap();
        assert_eq!(result.operation_id.as_deref(), Some(resumed.op_id.as_str()));
        assert_eq!(result.started_at.as_deref(), Some(NOW));

        // Older interrupted updates persist the admission start and interruption separately.
        before = recovered;
        before.lifecycle.interruption = Some(crate::sandbox::SandboxInterruption {
            cause: crate::sandbox::SandboxInterruptionCause::RuntimeUnavailable,
            detected_at: lost_at.clone(),
            memory_limit_mib: before.profile.content.memory_mib,
        });
        let lease = before.in_flight_operation().unwrap().clone();
        before
            .park_failed_runtime_update(
                TypedFailure {
                    class: "terminal_validation".into(),
                    detail: "Synthetic refusal".into(),
                },
                &lease,
                lost_at.clone(),
            )
            .unwrap();
        let enabled = SandboxLifecycleResult::observe(&before, None, at(960), true).unwrap();
        assert_eq!(enabled.code, Some("runtime_update_stalled"));
        assert!(enabled.actions.contains(&SandboxLifecycleAction::Retire));
        before.lifecycle.interruption = None;
        let unrelated = SandboxLifecycleResult::observe(&before, None, at(960), true).unwrap();
        assert_eq!(unrelated.code, Some("runtime_update_stalled"));
    }
}

#[test]
fn repeated_runtime_loss_during_update_rollback_keeps_the_original_deadline() {
    let mut sandbox = native();
    admit(&mut sandbox);
    let original = sandbox.in_flight_operation().unwrap().clone();
    let rollback_image = sandbox.lifecycle.rollback_image.clone().unwrap();
    sandbox
        .recover_runtime_loss_with_cause(
            &[],
            true,
            SandboxInterruptionCause::RuntimeUnavailable,
            crate::rfc3339_at(at(30)),
        )
        .unwrap();
    provision(&mut sandbox);
    let executing = sandbox.in_flight_operation().unwrap().clone();
    sandbox
        .park_failed_runtime_update(
            TypedFailure {
                class: "terminal_validation".into(),
                detail: "Synthetic refusal".into(),
            },
            &executing,
            crate::rfc3339_at(at(60)),
        )
        .unwrap();
    let update = sandbox.runtime_update_request().unwrap().clone();

    sandbox
        .recover_runtime_loss_with_cause(
            &[],
            true,
            SandboxInterruptionCause::RuntimeUnavailable,
            crate::rfc3339_at(at(130)),
        )
        .unwrap();

    let resumed = sandbox.in_flight_operation().unwrap();
    assert_eq!(resumed.phase, OpExecPhase::FencingRollback);
    assert_eq!(resumed.op_id, original.op_id);
    assert_eq!(resumed.originating_fence(), original.originating_fence());
    assert_eq!(resumed.deadline_at_ms, original.deadline_at_ms);
    assert_eq!(
        resumed.effect_keys(sandbox.id.as_str()),
        original.effect_keys(sandbox.id.as_str())
    );
    assert!(resumed.op_fence > executing.op_fence);
    assert_eq!(sandbox.runtime_update_request(), Some(&update));
    assert_eq!(
        sandbox.lifecycle.rollback_image.as_deref(),
        Some(rollback_image.as_str())
    );
}

fn native_rotation_request() -> Option<crate::sandbox::SandboxRuntimeUpdateState> {
    let mut value = native();
    admit(&mut value);
    value.lifecycle.runtime_update
}

#[test]
fn only_a_stalled_rotation_reports_the_new_owner_retirement_projection() {
    let mut value = native();
    admit(&mut value);
    let lease = value.in_flight_operation().unwrap().clone();
    value
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "Fixture".into(),
            },
            &lease,
            NOW.into(),
        )
        .unwrap();
    let project =
        |row: &Sandbox, owner| SandboxLifecycleResult::observe(row, None, at(960), owner).unwrap();
    let result = project(&value, true);
    assert_eq!(result.code, Some("runtime_update_stalled"));
    assert!(result.actions.contains(&SandboxLifecycleAction::Retire));
    assert!(!project(&value, false)
        .actions
        .contains(&SandboxLifecycleAction::Retire));

    let mut executing = value.operation_lease().unwrap().clone();
    executing.phase = OpExecPhase::Executing;
    value.hydrate_operation_lease(Some(executing));
    assert_eq!(project(&value, true).code, Some("lifecycle_wait_exceeded"));
}

#[test]
fn runtime_update_parked_and_numbered_operations_are_publicly_observable() {
    let rotation = parked(false);
    let rolled_back_paused = parked(true);
    let mut paused = native();
    let pause = successor(&paused, MajorOpKind::PauseSandbox);
    paused.begin_pause(NOW.into(), None, pause).unwrap();
    let active = native();

    assert!(crate::sandbox::runtime_update_parked(&rotation));
    assert!(crate::sandbox::runtime_update_parked(&rolled_back_paused));
    assert!(!crate::sandbox::runtime_update_parked(&paused));
    assert!(!crate::sandbox::runtime_update_parked(&active));

    let mut reviving = native();
    crate::sandbox::runtime_update_lifecycle_tests::pause(&mut reviving);
    let revive = successor(&reviving, MajorOpKind::ReviveSandbox);
    reviving.begin_revive(NOW.into(), revive).unwrap();
    for (sandbox, kind, stored_kind) in [
        (paused, MajorOpKind::PauseSandbox, "pause_sandbox"),
        (reviving, MajorOpKind::ReviveSandbox, "revive_sandbox"),
        (
            rotation,
            MajorOpKind::UpdateSandboxImage,
            "update_sandbox_image",
        ),
    ] {
        let operation = sandbox.operation_lease().unwrap();
        assert_eq!(operation.op_kind, kind);
        assert_eq!(
            serde_json::to_value(operation).unwrap()["op_kind"],
            stored_kind
        );
        let result = SandboxLifecycleResult::observe(&sandbox, None, at(0), false).unwrap();
        assert_eq!(
            result.operation_id.as_deref(),
            Some(operation.op_id.as_str())
        );
        assert_eq!(result.started_at.as_deref(), Some(NOW));
    }
}
