//! Concurrent receipt acceptance and application preserve the live hierarchy.
use super::*;

#[tokio::test]
async fn sandbox_controls_concurrent_acceptance_and_application_preserve_live_tree() {
    let f = Fixture::new().await;
    f.store.admit_agent(admission("keep-agent")).await.unwrap();
    let before = f.store.lock().clone();
    let revision = before.domain.sandboxes[&sandbox(4).id].revision;
    let (left, right) = tokio::join!(
        f.admit("owner", SandboxControl::Pause, "retry", revision),
        f.admit("owner", SandboxControl::Pause, "retry", revision)
    );
    let record = left.unwrap();
    assert_eq!(record, right.unwrap());
    assert!(matches!(
        f.admit("owner", SandboxControl::Revive, "other", revision)
            .await,
        Err(SandboxControlServiceError::Store(SandboxControlError::Busy))
    ));
    let proof = f.proof("owner", &record).await;
    let (left, right) = tokio::join!(
        f.store.apply_sandbox_control(&record, proof.clone()),
        f.store.apply_sandbox_control(&record, proof)
    );
    let applied = left.unwrap();
    assert_eq!(right, Err(SandboxControlError::Conflict));
    assert!(matches!(
        applied.status,
        SandboxControlStatus::Applied {
            disposition: SandboxControlDisposition::Scheduled,
            ..
        }
    ));
    assert_eq!(
        f.admit("owner", SandboxControl::Pause, "retry", revision)
            .await
            .unwrap(),
        applied
    );
    assert!(matches!(
        f.admit("owner", SandboxControl::Pause, "retry", revision + 1)
            .await,
        Err(SandboxControlServiceError::Store(
            SandboxControlError::IdempotencyConflict
        ))
    ));
    let after = f.store.lock();
    let root = &after.domain.sandboxes[&sandbox(4).id];
    assert_eq!(root.status, SandboxStatus::Pausing);
    assert_eq!(root.runtime, before.domain.sandboxes[&root.id].runtime);
    assert_eq!(root.profile, before.domain.sandboxes[&root.id].profile);
    assert_eq!(root.credential, before.domain.sandboxes[&root.id].credential);
    assert_eq!(root.owner, before.domain.sandboxes[&root.id].owner);
    assert_eq!(after.domain.agents, before.domain.agents);
    assert_eq!(after.domain.agent_logs, before.domain.agent_logs);
    assert_eq!(after.domain.worktrees, before.domain.worktrees);
    assert_eq!(after.domain.workspaces, before.domain.workspaces);
    assert_eq!(
        after.domain.agent_creation_provenance,
        before.domain.agent_creation_provenance
    );
    assert_eq!(
        after.domain.sandbox_events[&root.id].len(),
        before.domain.sandbox_events.get(&root.id).map_or(0, Vec::len) + 1
    );
    assert_eq!(after.sandbox_controls.len(), 1);
}

#[tokio::test]
async fn queued_control_keeps_original_result_deadline_when_applied_later() {
    use crate::sandbox::{SandboxLifecycleResult, SandboxLifecycleResultState};
    let f = Fixture::new().await;
    let revision = f.store.lock().domain.sandboxes[&sandbox(4).id].revision;
    let mut record = f
        .admit("owner", SandboxControl::Pause, "bounded", revision)
        .await
        .unwrap();
    let now = SystemTime::now();
    record.admitted_at = crate::rfc3339_at(now - Duration::from_secs(100));
    record.queue_deadline = crate::rfc3339_at(now + Duration::from_secs(200));
    record.validate().unwrap();
    let original = SandboxLifecycleResult::queued_control(&record, now).unwrap();
    assert_eq!(
        original.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    let replica: SandboxControlRecord =
        serde_json::from_str(&serde_json::to_string(&record).unwrap()).unwrap();
    assert_eq!(
        SandboxLifecycleResult::queued_control(&replica, now),
        Some(original.clone())
    );
    let parent = f.store.get_sandbox(&sandbox(4).id).await.unwrap().unwrap();
    let admitted_at_ms =
        i64::try_from(crate::seconds_from_rfc3339(&record.admitted_at).unwrap()).unwrap() * 1_000;
    let lease = crate::sandbox::lifecycle::ActiveOpLease::successor(
        parent.operation_lease(),
        format!("pause:{}", parent.id),
        crate::sandbox::lifecycle::MajorOpKind::PauseSandbox,
        "unclaimed".into(),
        admitted_at_ms,
    )
    .unwrap();
    let SandboxControlPlan::Transition {
        sandbox: applied, ..
    } = plan_sandbox_control(&record, &parent, &crate::rfc3339_at(now), Some(lease)).unwrap()
    else {
        panic!("expected pause")
    };
    let result = SandboxLifecycleResult::observe(&applied, None, now, true).unwrap();
    assert_eq!(result.started_at, original.started_at);
    assert_eq!(result.result_due_at, original.result_due_at);
    assert_eq!(
        result.state,
        SandboxLifecycleResultState::RecoverablePending
    );
    assert!(matches!(
        plan_sandbox_control(&record, &parent, &record.queue_deadline, None).unwrap(),
        SandboxControlPlan::Reject(SandboxControlFailure::QueueExpired)
    ));
    assert!(SandboxLifecycleResult::queued_control(
        &record
            .rejected(SandboxControlFailure::QueueExpired, &record.queue_deadline)
            .unwrap(),
        now
    )
    .is_none());
}

#[tokio::test]
async fn captured_pause_keeps_its_issued_admission_after_settlement() {
    use crate::sandbox::SandboxLifecycleResult;

    let f = Fixture::new().await;
    let parent = f.store.get_sandbox(&sandbox(4).id).await.unwrap().unwrap();
    let queued = f
        .admit("owner", SandboxControl::Pause, "captured", parent.revision)
        .await
        .unwrap();
    let expected = SandboxLifecycleResult::queued_control(&queued, SystemTime::now()).unwrap();
    let next_second = SystemTime::UNIX_EPOCH
        + Duration::from_secs(crate::seconds_from_rfc3339(&queued.admitted_at).unwrap() + 1);
    tokio::time::sleep(
        next_second
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    )
    .await;
    let applied = f
        .store
        .apply_sandbox_control(&queued, f.proof("owner", &queued).await)
        .await
        .unwrap();
    assert!(
        matches!(&applied.status, SandboxControlStatus::Applied { at, disposition: SandboxControlDisposition::Scheduled, .. } if at > &queued.admitted_at)
    );
    let captured = f.store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let lease = captured.in_flight_operation().unwrap();
    let mut settled = captured.clone();
    settled
        .complete_lifecycle_runtime_suspension(
            &lease.owner_member,
            lease.op_fence,
            crate::now_rfc3339(),
        )
        .unwrap();
    f.store
        .save_sandbox(captured.revision, settled)
        .await
        .unwrap();

    let proof = f.store.lifecycle_result_admission(&captured).await.unwrap();
    let observed = SandboxLifecycleResult::observe_with_admission(
        &captured,
        None,
        proof.as_ref(),
        SystemTime::now(),
        true,
    )
    .unwrap();
    assert_eq!(observed.operation_id, expected.operation_id);
    assert_eq!(
        observed.started_at, expected.started_at,
        "captured Pause start after settlement"
    );
    assert_eq!(observed.result_due_at, expected.result_due_at);

    let mut wrong_incarnation = captured.clone();
    wrong_incarnation.created_at = crate::now_rfc3339();
    assert_ne!(wrong_incarnation.created_at, captured.created_at);
    assert!(f
        .store
        .lifecycle_result_admission(&wrong_incarnation)
        .await
        .unwrap()
        .is_none());
    let mut prior_revision = captured.clone();
    prior_revision.revision = parent.revision;
    assert!(f
        .store
        .lifecycle_result_admission(&prior_revision)
        .await
        .unwrap()
        .is_none());
}
