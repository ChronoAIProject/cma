mod rollback_fence;

use super::*;
use tokio::sync::oneshot;

mod control_fixture_backend;
use control_fixture_backend::{ControlFixtureBackend, HeldInspection, HeldRestartReply};

fn maintain_owner(
    fixture: &super::cleanup_scheduling_tests::ScopedDeleteFixture,
) -> tokio::task::JoinHandle<()> {
    let coordinator = fixture.coordinator.clone();
    tokio::spawn(async move {
        let period = Duration::from_millis(layer2_core::agent_ownership::HEARTBEAT_INTERVAL_MS);
        let mut interval = tokio::time::interval(period);
        loop {
            interval.tick().await;
            coordinator.maintain().await.unwrap();
        }
    })
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_stop_survives_renewed_lease_during_runtime_inspection() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;
    use layer2_core::sandbox::store::AgentStopRequest;

    let inspection = Arc::new(Mutex::new(None));
    let arm = inspection.clone();
    let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(move |inner| {
        Arc::new(ControlFixtureBackend {
            inner,
            inspection,
            hold: Mutex::new(None),
            refuse_open: false,
        })
    })))
    .await;
    let maintenance = maintain_owner(&fixture);
    let harness = &fixture.harness;
    let agent = harness.admit("stop-renewal", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    let (observed, inspecting) = oneshot::channel();
    let (resume, release) = oneshot::channel();
    *arm.lock().unwrap() = Some(HeldInspection { observed, release });
    let first = fixture.run(&candidate);
    tokio::pin!(first);
    tokio::select! {
        observed = inspecting => observed.unwrap(),
        outcome = &mut first => panic!("Stop ended before inspection: {outcome:?}"),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("Stop did not inspect runtime"),
    }
    let before = fixture.lease(&agent.id).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    fixture
        .coordinator
        .renew_tracked_lifecycle_leases()
        .await
        .unwrap();
    let after = fixture.lease(&agent.id).await;
    assert!(after.renews(&before));
    assert!(after.lease_until_ms > before.lease_until_ms);
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    let remaining = u64::try_from(before.lease_until_ms.saturating_sub(now)).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(remaining + 10)).await;
    let now = mongodb::bson::DateTime::now().timestamp_millis();
    assert!(before.lease_until_ms < now && now < after.lease_until_ms);
    resume.send(()).unwrap();
    assert_eq!(first.await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.operation_fence(), before.op_fence);
    assert_eq!(
        stopped.conversation.last_seq,
        ready.conversation.last_seq + 1
    );
    maintenance.abort();
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_c5_restart_45s_late_open_cannot_publish() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::{agent_process_proof::RestartObservation, agent_worker::ScheduleOutcome};
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::AgentStopRequest;
    use layer2_core::sandbox::{AgentRestartControl, AgentRestartService};
    use layer2_core::{Authorization, Caller, Capability};

    let (observed, committed) = oneshot::channel();
    let (release, resume) = oneshot::channel();
    let (delivered, late_delivery) = oneshot::channel();
    let inspection = Arc::new(Mutex::new(None));
    let arm_inspection = inspection.clone();
    let fixture = ScopedDeleteFixture::with_runtime(Some(Box::new(move |inner| {
        Arc::new(ControlFixtureBackend {
            inner,
            inspection,
            hold: Mutex::new(Some(HeldRestartReply {
                observed,
                release: resume,
                delivered,
            })),
            refuse_open: false,
        })
    })))
    .await;
    let maintenance = maintain_owner(&fixture);
    let harness = &fixture.harness;
    let agent = harness.admit("restart-timeout", vec![]).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    harness
        .store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Stopped);
    let caller = Caller {
        subject: agent.owner.clone(),
        authorization: Authorization::new([Capability::UseOwnSandboxes]),
    };
    let service = AgentRestartService::new(
        harness.store.clone(),
        Arc::new(RestartObservation {
            store: harness.store.clone(),
        }),
    );
    let accepted = service
        .restart(&caller, &agent.id, "restart-timeout")
        .await
        .unwrap();
    let lease = fixture.lease(&agent.id).await;
    assert_eq!(lease.op_kind, MajorOpKind::RestartAgent);
    let accepted_ms = layer2_core::seconds_from_rfc3339(&accepted.accepted_at).unwrap() * 1_000;
    assert_eq!(
        u64::try_from(lease.deadline_at_ms).unwrap(),
        accepted_ms + 45_000
    );
    let (observed, inspecting) = oneshot::channel();
    let (resume, release_inspection) = oneshot::channel();
    *arm_inspection.lock().unwrap() = Some(HeldInspection {
        observed,
        release: release_inspection,
    });
    let first = fixture.run(&candidate);
    tokio::pin!(first);
    tokio::select! {
        result = inspecting => result.unwrap(),
        outcome = &mut first => panic!("restart ended before inspection: {outcome:?}"),
        _ = tokio::time::sleep(Duration::from_secs(10)) => panic!("restart did not inspect runtime"),
    }
    let before = fixture.lease(&agent.id).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    fixture
        .coordinator
        .renew_tracked_lifecycle_leases()
        .await
        .unwrap();
    let renewed = fixture.lease(&agent.id).await;
    assert!(renewed.lease_until_ms > before.lease_until_ms);
    assert_eq!(renewed.op_fence, before.op_fence);
    assert_eq!(renewed.deadline_at_ms, before.deadline_at_ms);
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let remaining = u64::try_from(before.lease_until_ms.saturating_sub(now_ms)).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(remaining + 1)).await;
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    assert!(before.lease_until_ms < now_ms && now_ms < renewed.lease_until_ms);
    resume.send(()).unwrap();
    let reply = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::select! {
            reply = committed => reply.unwrap(),
            outcome = &mut first => panic!("Restart finished before the receiver opened the slot: {outcome:?}"),
        }
    }).await.unwrap();
    assert_eq!(reply.authority_fence, lease.op_fence);
    let pending = fixture.lease(&agent.id).await;
    assert_eq!(pending.op_id, lease.op_id);
    assert_eq!(pending.op_kind, MajorOpKind::RestartAgent);
    assert_eq!(pending.phase, OpExecPhase::Executing);
    assert_eq!(
        harness.stored(&agent.id).await.status,
        AgentStatus::Restarting
    );
    tokio::time::timeout(Duration::from_secs(12), first)
        .await
        .expect("the attempt must release its expired worker lease");
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let remaining = u64::try_from(lease.deadline_at_ms.saturating_sub(now_ms)).unwrap_or_default();
    tokio::time::sleep(Duration::from_millis(remaining)).await;
    let rolling_back_base = harness.stored(&agent.id).await;
    let rollback_at_ms = mongodb::bson::DateTime::now().timestamp_millis();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(
        stopped.conversation.conversation_id,
        ready.conversation.conversation_id
    );
    let row = fixture.row(&agent.id).await;
    let finality = row.get_document("agent_restart_rollback_finality").unwrap();
    let reservation = finality.get_document("reservation").unwrap();
    assert!(
        reservation.get_i64("authority_fence").unwrap()
            > i64::try_from(reply.authority_fence).unwrap()
    );
    // Replay the fence with the rollback attempt's lease, not one already expired at dispatch.
    let mut rollback_lease = pending
        .reacquire_expired(rollback_at_ms)
        .expect("reacquired rollback lease");
    rollback_lease.phase = OpExecPhase::FencingRollback;
    assert_eq!(
        i64::try_from(rollback_lease.op_fence).unwrap(),
        reservation.get_i64("write_fence").unwrap()
    );
    let mut rolling_back = rolling_back_base;
    rolling_back.hydrate_operation_lease(Some(rollback_lease.clone()));
    rollback_fence::assert_settled_fence(&fixture.database, &rolling_back, &rollback_lease, &row)
        .await;
    assert!(!row.contains_key("agent_restart_open_qualification"));
    assert!(harness
        .backend
        .snapshot(&harness.runtime)
        .await
        .unwrap()
        .agents
        .is_empty());
    release.send(()).unwrap();
    assert!(!tokio::time::timeout(Duration::from_secs(5), late_delivery)
        .await
        .unwrap()
        .unwrap());
    assert_eq!(harness.stored(&agent.id).await, stopped);
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    rollback_fence::assert_subsequent_restart(
        &fixture,
        &service,
        &caller,
        &stopped,
        &rollback_lease,
    )
    .await;
    maintenance.abort();
    fixture.database.drop().await.unwrap();
}

async fn refused_open_fixture() -> super::cleanup_scheduling_tests::ScopedDeleteFixture {
    super::cleanup_scheduling_tests::ScopedDeleteFixture::with_runtime(Some(Box::new(|inner| {
        Arc::new(ControlFixtureBackend {
            inner,
            hold: Mutex::new(None),
            inspection: Arc::default(),
            refuse_open: true,
        })
    })))
    .await
}

pub(super) async fn exercise_terminal_runtime_rejection_fails_agent_and_worktree_atomically() {
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = refused_open_fixture().await;
    let harness = &fixture.harness;
    let agent = harness.admit("rejected", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let failed = harness.stored(&agent.id).await;
    let worktree = harness
        .store
        .get_worktree(&failed.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, AgentStatus::Failed);
    assert!(failed.work.is_settled());
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("startup_failure_receipt"));
    assert_eq!(
        failed
            .failure
            .as_ref()
            .map(|failure| failure.class.as_str()),
        Some("agent_startup_refused")
    );
    let logs = harness.store.agent_log(&agent.id, 0, 20).await.unwrap();
    assert!(matches!(
        logs.last().map(|entry| &entry.kind),
        Some(AgentLogKind::StatusChanged {
            from: AgentStatus::Starting,
            to: AgentStatus::Failed,
        })
    ));
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn stop_retains_resources_then_delete_removes_them_in_runtime_order() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("cleanup", Vec::new()).await;
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let ready = harness.stored(&agent.id).await;
    assert_eq!(ready.status, AgentStatus::Ready);
    let target = Harness::target(&ready);
    let slot = AgentSlot::new(agent.id.as_str());
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let checkout = (harness.workspace.name.clone(), worktree.name);
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&ready),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(harness.registry.resolve(&target).is_none());
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(snapshot.homes.contains_key(&slot));
    assert!(snapshot.worktrees.contains_key(&checkout));
    let stop = fixture.lease(&agent.id).await;
    let acknowledgement = harness
        .store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(acknowledgement.stop.operation_id, stop.op_id);
    assert_eq!(
        Some(&acknowledgement.conversation_id),
        ready.conversation.conversation_id.as_ref()
    );

    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(
        fixture.run(&fixture.candidate(&agent.id).await).await,
        ScheduleOutcome::Completed
    );
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.work.is_settled());
    let delete = fixture.lease(&agent.id).await;
    assert!(delete.op_fence > stop.op_fence);
    let worktree = harness
        .store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(worktree.status, WorktreeStatus::Removed);
    let snapshot = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(!snapshot.agents.contains_key(&slot));
    assert!(!snapshot.homes.contains_key(&slot));
    assert!(!snapshot.worktrees.contains_key(&checkout));
    let logs = harness.store.agent_log(&agent.id, 0, 40).await.unwrap();
    let stopped_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Stopped { .. }))
        .unwrap();
    let deleted_index = logs
        .iter()
        .position(|entry| matches!(entry.kind, AgentLogKind::Deleted))
        .unwrap();
    assert!(stopped_index < deleted_index);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_deletion_after_rejected_creation_compensates_durable_intent() {
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = refused_open_fixture().await;
    let harness = &fixture.harness;
    let agent = harness.admit("failed-cleanup", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let failed = harness.stored(&agent.id).await;
    assert_eq!(failed.status, AgentStatus::Failed);
    let before = harness.backend.snapshot(&harness.runtime).await.unwrap();
    assert!(before.agents.is_empty() && before.worktrees.is_empty() && before.homes.is_empty());
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&failed),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();

    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let deleted = harness.stored(&agent.id).await;
    assert_eq!(deleted.status, AgentStatus::Deleted);
    assert!(deleted.work.cleanup_debt.is_empty());
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Removed
    );
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("agent_delete_finality"));
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Idle);
    fixture.database.drop().await.unwrap();
}

pub(super) async fn exercise_stop_and_delete_before_startup_skip_every_runtime_agent_resource() {
    use super::cleanup_scheduling_tests::ScopedDeleteFixture;
    use crate::sandbox::agent_worker::ScheduleOutcome;

    let fixture = ScopedDeleteFixture::new().await;
    let harness = &fixture.harness;
    let agent = harness.admit("early-stop", Vec::new()).await;
    let candidate = fixture.candidate(&agent.id).await;
    let before = harness.backend.snapshot(&harness.runtime).await.unwrap();
    harness
        .store
        .schedule_agent_stop(layer2_core::sandbox::store::AgentStopRequest {
            target: AgentControlTarget::from(&agent),
            reason: AgentStopReason::Owner,
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    let stopped = harness.stored(&agent.id).await;
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert!(stopped.conversation.conversation_id.is_none());
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    assert_eq!(
        harness
            .store
            .get_worktree(&agent.worktree_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        WorktreeStatus::Failed
    );
    harness
        .store
        .schedule_agent_delete(AgentDeleteRequest {
            target: AgentControlTarget::from(&stopped),
            requested_at: layer2_core::now_rfc3339(),
        })
        .await
        .unwrap();
    assert_eq!(fixture.run(&candidate).await, ScheduleOutcome::Completed);
    assert_eq!(harness.stored(&agent.id).await.status, AgentStatus::Deleted);
    assert!(fixture
        .row(&agent.id)
        .await
        .contains_key("agent_delete_finality"));
    assert_eq!(fixture.attachments.0.load(Ordering::SeqCst), 0);
    assert_eq!(
        harness.backend.snapshot(&harness.runtime).await.unwrap(),
        before
    );
    fixture.database.drop().await.unwrap();
}
