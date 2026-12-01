use super::*;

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
    for attempt in 13..=14 {
        let claimed = f.claim(&initial.id).await;
        assert_eq!(
            f.retry(&f.scope.harness.store, &claimed).await.unwrap(),
            TransitionOutcome::Applied
        );
        let saved = f.scope.harness.stored(&initial.id).await;
        assert_retry(&claimed.agent, &saved, 300);
        assert_eq!(saved.work.attempts, attempt);
        assert_eq!(saved.conversation.last_seq, initial.conversation.last_seq);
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
