use super::*;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn delete_cleans_snapshots_before_retirement_and_preserves_history_until_grace() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    crate::sandbox::worker_tests::retirement_checkpoint_tests::retirement_across_restart_preserves_history_without_snapshot_cleanup(database, store).await;
    let mut fixture = Fixture::open().await;
    let now = DateTime::now().timestamp_millis();
    let due = fixture.due(now).await;
    let [debt] = due.as_slice() else {
        panic!("expected one credential debt")
    };
    assert_eq!(fixture.publish(now).await, RetirementPublication::Pending);
    fixture.revoke(debt, 204).await;
    let retired = fixture.assert_retired(now).await;
    let events = fixture
        .store
        .sandbox_events(&retired.id, 0, 50)
        .await
        .unwrap();
    assert!(!events.is_empty());
    let early = retirement_time(now, GRACE - Duration::from_secs(1)).unwrap();
    assert!(matches!(
        fixture
            .store
            .purge_sandbox(&retired.id, retired.revision, &early)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(
        fixture
            .store
            .sandbox_events(&retired.id, 0, 50)
            .await
            .unwrap(),
        events
    );
    fixture
        .store
        .purge_sandbox(
            &retired.id,
            retired.revision,
            retired.purge_after.as_deref().unwrap(),
        )
        .await
        .unwrap();
    assert!(fixture
        .store
        .get_sandbox(&retired.id)
        .await
        .unwrap()
        .is_none());
    assert!(fixture
        .store
        .list_sandboxes(&retired.owner, &PageRequest::default())
        .await
        .unwrap()
        .items
        .is_empty());
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        1
    );
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn failed_retirement_revocation_is_durable_debt_and_retried() {
    let mut fixture = Fixture::open().await;
    let now = DateTime::now().timestamp_millis();
    let due = fixture.due(now).await;
    let [debt] = due.as_slice() else {
        panic!("expected one credential debt")
    };
    let pending = fixture.revoke(debt, 503).await;
    assert!(pending.get_i64("next_attempt_at_ms").unwrap() > now);
    let retained = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.status, SandboxStatus::Retiring);
    assert_eq!(retained.runtime, fixture.parent.runtime);
    assert!(retained.purge_after.is_none());
    let lease = retained.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.op_fence, fixture.receipt.op_fence);
    assert!(fixture.due(now).await.is_empty());
    assert_eq!(fixture.publish(now).await, RetirementPublication::Pending);
    let retry = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let now = DateTime::now().timestamp_millis();
            if let [retry] = fixture.due(now).await.as_slice() {
                break retry.clone();
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(retry.debt_key, debt.debt_key);
    assert_eq!(retry.payload, debt.payload);
    assert_eq!(retry.attempts, 1);
    fixture.revoke(&retry, 204).await;
    let now = DateTime::now().timestamp_millis();
    fixture.assert_retired(now).await;
    assert!(fixture.due(now).await.is_empty());
    assert_eq!(
        fixture
            .peer
            .count_route("DELETE", &format!("/api/v1/api-keys/{KEY}")),
        2
    );
    fixture.database.drop().await.unwrap();
}
