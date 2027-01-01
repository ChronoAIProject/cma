use super::*;
use crate::agent_manager::shard_router::DispatchFixture;
use crate::sandbox::agent_worker::WorkerFailure;
use crate::sandbox::agent_worker_tests::work_retry_policy_tests::worker;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn capacity_and_marked_retries_park_without_consuming_completion_reserve() {
    let f = Fixture::new().await;
    let initial = f.pending(MajorOpKind::StopAgent).await;
    let original = f.scope.lease(&initial.id).await;
    f.scope
        .database
        .collection::<Document>("agents")
        .update_one(
            doc! { "_id": initial.id.as_str() },
            doc! { "$set": { "record.work.attempts": 12_i64 } },
        )
        .await
        .unwrap();
    let worker = worker(&f.scope.harness, "fixture-member", true);
    let failure = WorkerFailure::retryable("agent_cleanup_unavailable", "synthetic refusal");
    for attempt in 13..=14 {
        let claimed = f.claim(&initial.id).await;
        let decision = worker.retry_decision(&claimed.agent, &failure, Duration::from_secs(30));
        assert!(decision.parked);
        assert_eq!(decision.delay, Duration::from_secs(1_800));
        assert_eq!(
            f.retry_after(&f.scope.harness.store, &claimed, decision.delay)
                .await
                .unwrap(),
            TransitionOutcome::Applied,
        );
        let saved = f.scope.harness.stored(&initial.id).await;
        assert_retry(&claimed.agent, &saved, 1_800);
        assert_eq!(saved.work.attempts, attempt);
        assert_capacity_marker(&f.scope.harness.store, &saved).await;
        let placement = DispatchRouting::fixture();
        let snapshot = placement.snapshot(tokio::time::Instant::now()).unwrap();
        let early = f
            .scope
            .harness
            .store
            .due_scoped_agent_controls(
                &snapshot.work_scope().unwrap(),
                SystemTime::now(),
                8,
                &Default::default(),
            )
            .await
            .unwrap();
        assert!(early.iter().all(|candidate| candidate.id != initial.id));
        let lease = f.scope.lease(&initial.id).await;
        assert_eq!(lease.op_id, original.op_id);
        assert_eq!(lease.originating_fence(), original.originating_fence());
        make_retry_due(&f.scope, &initial.id).await;
    }
    let candidate = f.scope.candidate(&initial.id).await;
    assert_eq!(f.scope.run(&candidate).await, ScheduleOutcome::Completed);
    let completed = f.scope.harness.stored(&initial.id).await;
    assert_eq!(completed.status, AgentStatus::Stopped);
    assert!(completed.work.is_settled());
    assert!(completed.conversation.last_seq > initial.conversation.last_seq);
    f.cleanup().await;
}
