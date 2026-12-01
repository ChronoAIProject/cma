use super::*;
use crate::sandbox::lifecycle_tests::lease;
mod parked_runtime_update;
mod predecessor;
use crate::sandbox::{lifecycle_test_support, SandboxReviveCause, SandboxReviveFailureClass};

fn at(offset: u64) -> SystemTime {
    UNIX_EPOCH
        + Duration::from_secs(
            crate::seconds_from_rfc3339(lifecycle_test_support::NOW).unwrap() + offset,
        )
}

#[test]
fn exhausted_retirement_preserves_the_original_operation_and_reports_terminal_failure() {
    let mut sandbox = lifecycle_test_support::sandbox();
    let admitted = lifecycle_test_support::NOW;
    let retirement = lease(None, "retire-sandbox", MajorOpKind::RetireSandbox, admitted);
    sandbox
        .begin_retirement(admitted.into(), retirement)
        .unwrap();
    let pending = SandboxLifecycleResult::observe(&sandbox, Some(admitted), at(90), true).unwrap();
    assert!(pending.continuing);

    sandbox.work.attempts = crate::sandbox::work_retry::WORK_RETRY_EXTERNAL_BUDGET;
    let fence = sandbox
        .work
        .claim(
            "worker".into(),
            &crate::rfc3339_at(at(120)),
            crate::rfc3339_at(at(180)),
        )
        .unwrap();
    sandbox.stop_retirement_work("worker", fence).unwrap();
    sandbox.validate().unwrap();
    let failed = SandboxLifecycleResult::observe(&sandbox, Some(admitted), at(120), true).unwrap();
    assert_eq!(failed.state, SandboxLifecycleResultState::Failed);
    assert_eq!(failed.code, Some("retirement_retry_exhausted"));
    let payload = serde_json::to_value(&failed).unwrap();
    assert!(payload.get("blocked_retirement_step").is_none());
    assert_eq!(failed.owner_slot_released, Some(false));
    assert!(!failed.continuing);
    assert_eq!(failed.retry_after_seconds, None);
    assert_eq!(failed.operation_id, pending.operation_id);
    assert_eq!(failed.started_at, pending.started_at);
    assert_eq!(failed.actions, [SandboxLifecycleAction::Observe]);
}

#[test]
fn durable_admission_bounds_observation_without_cancelling_slow_reopen() {
    let mut sandbox = lifecycle_test_support::sandbox();
    sandbox.lifecycle.checkpoints.latest = Some(lifecycle_test_support::checkpoint(
        1,
        lifecycle_test_support::NOW,
    ));
    crate::sandbox::lifecycle_execution_tests::seed_revive(
        &mut sandbox,
        SandboxReviveCause::ExplicitRequest,
    );
    let before = SandboxLifecycleResult::observe(&sandbox, None, at(89), true).unwrap();
    assert_eq!(before.state, SandboxLifecycleResultState::InProgress);
    let overdue = SandboxLifecycleResult::observe(&sandbox, None, at(90), true).unwrap();
    assert_eq!(
        overdue.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    assert_eq!(overdue.code, Some("lifecycle_wait_exceeded"));
    assert!(overdue.continuing);
    assert_eq!(overdue.retry_after_seconds, Some(5));
    assert!(overdue.actions.contains(&SandboxLifecycleAction::Retire));
    let writer = sandbox.in_flight_operation().unwrap();
    assert_eq!(writer.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(writer.phase, OpExecPhase::Executing);
    let takeover = writer
        .take_over("replacement-member".into(), writer.lease_until_ms)
        .unwrap();
    assert!(takeover.op_fence > writer.op_fence);
    assert_eq!(takeover.deadline_at_ms, writer.deadline_at_ms);
    sandbox.hydrate_operation_lease(Some(takeover));
    sandbox.updated_at = crate::rfc3339_at(at(200));
    sandbox.work.ready_at = crate::rfc3339_at(at(230));
    sandbox.work.attempts = 10;
    let mut replica: Sandbox =
        serde_json::from_str(&serde_json::to_string(&sandbox).unwrap()).unwrap();
    replica.hydrate_operation_lease(sandbox.operation_lease().cloned());
    for elapsed in [90, 119, 120, 299, 301, 960] {
        assert_eq!(
            SandboxLifecycleResult::observe(&replica, None, at(elapsed), true).unwrap(),
            overdue
        );
    }
    assert_eq!(sandbox.status, SandboxStatus::Reviving);
    sandbox
        .transition(SandboxStatus::Active, crate::rfc3339_at(at(200)), None)
        .unwrap();
    assert!(sandbox.in_flight_operation().is_none());
    assert!(SandboxLifecycleResult::observe(&sandbox, None, at(200), true).is_none());
}

fn failed_sandbox() -> (Sandbox, SandboxLifecycleResult) {
    let mut sandbox = lifecycle_test_support::sandbox();
    crate::sandbox::lifecycle_execution_tests::seed_pause(&mut sandbox, None);
    let admission = SandboxLifecycleResult::observe(&sandbox, None, at(0), true).unwrap();
    let operation = sandbox.in_flight_operation().unwrap().clone();
    assert_eq!(operation.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(operation.phase, OpExecPhase::Executing);
    // Model the persisted failure this read projection must still handle.
    let failed_at = crate::rfc3339_at(at(2));
    let failure = SandboxReviveFailureClass::RestoreFailed
        .typed_failure("runtime rejected lifecycle operation");
    sandbox.lifecycle.cancel_operation();
    sandbox
        .transition(SandboxStatus::Failed, failed_at.clone(), Some(failure))
        .unwrap();
    sandbox.work.settle(failed_at);
    assert!(sandbox.in_flight_operation().is_none());
    assert_eq!(sandbox.operation_lease(), Some(&operation));
    sandbox.validate().unwrap();
    (sandbox, admission)
}

#[test]
fn failed_lifecycle_writer_remains_readable_by_the_predecessor() {
    let (sandbox, _) = failed_sandbox();
    let predecessor = serde_json::from_value::<predecessor::PredecessorLifecycle>(
        serde_json::to_value(&sandbox.lifecycle).unwrap(),
    )
    .expect("a rolling predecessor must read a newly failed lifecycle");
    let mut old_writer = serde_json::to_value(&sandbox).unwrap();
    old_writer["lifecycle"] = serde_json::to_value(predecessor).unwrap();
    let mut new_reader: Sandbox = serde_json::from_value(old_writer).unwrap();
    new_reader.hydrate_operation_lease(sandbox.operation_lease().cloned());
    new_reader.validate().unwrap();
    assert_eq!(new_reader, sandbox);
}

#[test]
fn retained_failure_without_admission_history_has_an_explicit_result() {
    let (sandbox, _) = failed_sandbox();
    let bytes = serde_json::to_value(sandbox).unwrap();
    assert!(bytes["lifecycle"].get("failed_operation").is_none());
    let retained: Sandbox = serde_json::from_value(bytes).unwrap();
    let result = SandboxLifecycleResult::observe(&retained, None, at(600), true)
        .expect("retained failures must not silently omit the result");
    assert_eq!(result.state, SandboxLifecycleResultState::Failed);
    assert!(!result.continuing);
    assert_eq!(result.code, Some("lifecycle_failed_admission_unavailable"));
    assert!(result.operation_id.is_none());
    assert!(result.started_at.is_none());
    assert!(result.result_due_at.is_none());
    assert!(result.retry_after_seconds.is_none());
    assert!(result.actions.contains(&SandboxLifecycleAction::Retire));
    assert_eq!(
        SandboxLifecycleResult::observe(&retained, None, at(960), true),
        Some(result)
    );
}

#[test]
fn failure_and_retirement_never_advertise_unavailable_retries_or_retirement() {
    let (sandbox, original) = failed_sandbox();
    let admission = SandboxLifecycleAdmission {
        operation_id: original.operation_id.clone().unwrap(),
        requested_at: original.started_at.clone().unwrap(),
    };
    let sandbox_bytes = serde_json::to_vec(&sandbox).unwrap();
    let mut sandbox: Sandbox = serde_json::from_slice(&sandbox_bytes).unwrap();
    let failed = SandboxLifecycleResult::observe_with_admission(
        &sandbox,
        None,
        Some(&admission),
        at(2),
        true,
    )
    .unwrap();
    assert_eq!(failed.operation_id, original.operation_id);
    assert_eq!(failed.started_at, original.started_at);
    assert_eq!(failed.result_due_at, original.result_due_at);
    assert_eq!(failed.state, SandboxLifecycleResultState::Failed);
    assert!(!failed.continuing);
    assert_eq!(failed.retry_after_seconds, None);
    assert_eq!(
        SandboxLifecycleResult::observe_with_admission(
            &sandbox,
            None,
            Some(&admission),
            at(600),
            true
        )
        .unwrap(),
        failed
    );
    sandbox.updated_at = sandbox.created_at.clone();
    sandbox.validate().unwrap();
    assert_eq!(
        SandboxLifecycleResult::observe_with_admission(
            &sandbox,
            None,
            Some(&admission),
            at(600),
            true
        )
        .unwrap(),
        failed
    );
    assert!(serde_json::to_value(&failed)
        .unwrap()
        .get("retry_after_seconds")
        .is_none());
    assert_eq!(
        SandboxLifecycleResult::observe_with_admission(
            &sandbox,
            None,
            Some(&admission),
            at(0),
            false
        )
        .unwrap()
        .actions,
        vec![SandboxLifecycleAction::Observe]
    );
    let retired_at = crate::rfc3339_at(at(3));
    let retirement = lease(
        sandbox.operation_lease(),
        "retire-sandbox",
        MajorOpKind::RetireSandbox,
        &retired_at,
    );
    sandbox.begin_retirement(retired_at, retirement).unwrap();
    let typed = SandboxLifecycleResult::observe(&sandbox, None, at(100), true).unwrap();
    assert_eq!(typed.operation_id.as_deref(), Some("retire-sandbox"));
    // Exercise observation without a surviving operation row using the caller's historical admission.
    sandbox.hydrate_operation_lease(None);
    let retirement_without_admission = SandboxLifecycleResult::observe_with_admission(
        &sandbox,
        None,
        Some(&admission),
        at(100),
        true,
    )
    .unwrap();
    assert_eq!(
        retirement_without_admission.state,
        SandboxLifecycleResultState::InProgress
    );
    assert_eq!(
        retirement_without_admission.actions,
        vec![SandboxLifecycleAction::Observe]
    );
    assert!(retirement_without_admission.continuing);
    assert_eq!(retirement_without_admission.retry_after_seconds, Some(5));
    assert_eq!(
        retirement_without_admission.owner_slot_released,
        Some(false)
    );
    assert!(retirement_without_admission.operation_id.is_none());
    assert!(retirement_without_admission.started_at.is_none());
    assert!(retirement_without_admission.result_due_at.is_none());
    let retirement =
        SandboxLifecycleResult::observe(&sandbox, Some(lifecycle_test_support::NOW), at(90), true)
            .unwrap();
    assert_eq!(
        retirement.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    assert_eq!(retirement.actions, vec![SandboxLifecycleAction::Observe]);
    sandbox.updated_at = crate::rfc3339_at(at(500));
    assert_eq!(
        SandboxLifecycleResult::observe(&sandbox, Some(lifecycle_test_support::NOW), at(500), true)
            .unwrap(),
        retirement
    );
}

#[test]
fn history_recovers_admission_and_rejects_ambiguous_or_completed_work() {
    use crate::sandbox::{SandboxEvent, SandboxEventKind, SandboxInterruption};
    let (mut sandbox, original) = failed_sandbox();
    let mut event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: lifecycle_test_support::NOW.into(),
        kind: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: SandboxStatus::Pausing,
        },
    };
    let pause = sandbox.operation_lease().unwrap().clone();
    for (status, kind) in [
        (SandboxStatus::Pausing, MajorOpKind::PauseSandbox),
        (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox),
        (SandboxStatus::Rotating, MajorOpKind::UpdateSandboxImage),
    ] {
        let operation = lease(None, &pause.op_id, kind, &event.appended_at);
        sandbox.hydrate_operation_lease(Some(operation));
        event.kind = SandboxEventKind::StatusChanged {
            from: SandboxStatus::Active,
            to: status,
        };
        let admission =
            SandboxLifecycleAdmission::from_history(&sandbox, &[event.clone()], &[]).unwrap();
        assert_eq!(Some(admission.operation_id), original.operation_id);
        assert_eq!(Some(admission.requested_at), original.started_at);
    }
    sandbox.hydrate_operation_lease(Some(pause));
    assert!(SandboxLifecycleAdmission::from_history(&sandbox, &[event.clone()], &[]).is_none());
    event.kind = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Active,
        to: SandboxStatus::Pausing,
    };
    let settled = crate::sandbox::SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq: 1,
        appended_at: event.appended_at.clone(),
        kind: crate::sandbox::SandboxEventKind::StatusChanged {
            from: SandboxStatus::Pausing,
            to: SandboxStatus::Paused,
        },
    };
    event.seq = 2;
    assert!(
        SandboxLifecycleAdmission::from_history(&sandbox, &[event.clone(), settled], &[]).is_some()
    );
    sandbox.lifecycle.interruption = Some(SandboxInterruption {
        cause: Default::default(),
        detected_at: crate::rfc3339_at(at(1)),
        memory_limit_mib: 1024,
    });
    assert!(SandboxLifecycleAdmission::from_history(&sandbox, &[event.clone()], &[]).is_none());
    sandbox.lifecycle.interruption = None;
    event.kind = SandboxEventKind::StatusChanged {
        from: SandboxStatus::Reviving,
        to: SandboxStatus::Active,
    };
    assert!(SandboxLifecycleAdmission::from_history(&sandbox, &[event], &[]).is_none());
    assert!(SandboxLifecycleAdmission::from_history(&sandbox, &[], &[]).is_none());
}

#[test]
fn runtime_binding_does_not_reset_the_provisioning_deadline() {
    let mut sandbox = lifecycle_test_support::sandbox();
    let runtime = sandbox.runtime.take().expect("fixture runtime binding");
    sandbox.created_at = lifecycle_test_support::NOW.into();
    sandbox.status = SandboxStatus::Provisioning;
    let before_deadline = SandboxLifecycleResult::observe(&sandbox, None, at(89), true).unwrap();
    assert_eq!(
        before_deadline.state,
        SandboxLifecycleResultState::InProgress
    );
    let first = SandboxLifecycleResult::observe(&sandbox, None, at(90), true).unwrap();
    assert_eq!(first.state, SandboxLifecycleResultState::RecoverablePending);
    assert_eq!(first.code, Some("lifecycle_wait_exceeded"));
    assert_eq!(
        first.started_at.as_deref(),
        Some(lifecycle_test_support::NOW)
    );
    assert_eq!(first.operation_id, before_deadline.operation_id);
    sandbox.runtime = Some(runtime);
    sandbox.updated_at = crate::rfc3339_at(at(200));
    assert_eq!(
        SandboxLifecycleResult::observe(&sandbox, None, at(200), true).unwrap(),
        first
    );
}
