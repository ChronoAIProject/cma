use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_exhausted_abort_releases_the_claim_with_unchanged_parents() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    let (claimed, now) = fixture
        .claim_for(&waiting.id, Duration::from_secs(18 * 60))
        .await;
    let lease = claimed.work.lease.as_ref().unwrap();
    let requests_before = h.backend.requests().await.len();
    let tree_before = h
        .store
        .get_worktree(&claimed.worktree_id)
        .await
        .unwrap()
        .unwrap();

    // Each transaction aborts before publication. No parent revision advances.
    fixture.transient(doc! {"times": 5_i32}.into()).await;
    let result = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    fixture.disable().await;
    let deferred = h.stored(&claimed.id).await;
    let released = deferred.work.lease.is_none();
    let transaction_bodies = fixture.trace.bodies.load(Ordering::SeqCst);
    if result.is_err() || !released {
        fixture.cleanup().await;
        panic!("workspace wait did not release its claim after {transaction_bodies} transactions: {result:?}, released={released}");
    }
    assert!(transaction_bodies >= 6);
    assert_eq!(deferred.status, AgentStatus::Starting);
    assert_eq!(
        deferred.operation_lease().map(|lease| lease.op_kind),
        Some(MajorOpKind::StartAgent)
    );
    assert!(deferred.has_no_runtime_effects());
    assert_eq!(deferred.conversation, claimed.conversation);
    assert_eq!(h.backend.requests().await.len(), requests_before);
    assert_eq!(
        h.store
            .get_worktree(&claimed.worktree_id)
            .await
            .unwrap()
            .unwrap(),
        tree_before
    );
    assert!(deferred.work.ready_at < lease.expires_at);

    fixture.bootstrap.ready().await;
    let due = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&deferred.work.ready_at).unwrap());
    assert_eq!(
        h.worker.due_work(due, 10).await.unwrap(),
        vec![claimed.id.clone()]
    );
    assert!(h.worker.run_one(&claimed.id, due).await.unwrap());
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_bound(&fixture, &claimed, &workspace, requests_before).await;
    assert_eq!(
        h.stored(&claimed.id).await.work.next_fence,
        claimed.work.next_fence + 1
    );
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_claim_expires_for_rediscovery_when_requeue_also_aborts() {
    let fixture = Fixture::new().await;
    let h = &fixture.bootstrap.harness;
    let waiting = fixture.bootstrap.admit(Some("queued prompt")).await;
    let (claimed, now) = fixture
        .claim_for(&waiting.id, Duration::from_secs(18 * 60))
        .await;
    let lease = claimed.work.lease.as_ref().unwrap();
    let requests_before = h.backend.requests().await.len();

    fixture.transient(doc! {"times": 20_i32}.into()).await;
    let outcome = h
        .worker
        .execute_claimed_for_test(claimed.clone(), now)
        .await;
    fixture.disable().await;
    assert_eq!(outcome, Err(SandboxStoreError::Conflict));
    assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 20);
    assert_eq!(h.stored(&claimed.id).await, claimed);
    assert_eq!(h.backend.requests().await.len(), requests_before);

    let due = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&lease.expires_at).unwrap());
    assert!(due <= now + Duration::from_secs(30));
    fixture.bootstrap.ready().await;
    assert!(h
        .worker
        .due_work(due - Duration::from_secs(1), 10)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        h.worker.due_work(due, 10).await.unwrap(),
        vec![claimed.id.clone()]
    );
    assert!(h.worker.run_one(&claimed.id, due).await.unwrap());
    let workspace = h
        .store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    assert_bound(&fixture, &claimed, &workspace, requests_before).await;
    assert_eq!(
        h.stored(&claimed.id).await.work.next_fence,
        claimed.work.next_fence + 1
    );
    fixture.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing to a disposable replica set"]
async fn workspace_wait_claim_retry_preserves_the_lineage_and_refuses_a_peer_winner() {
    use crate::sandbox::lifecycle_failure::{LifecycleAttempt, Phase};
    use layer2_core::sandbox::store::{AgentWorkClaimDetail, AgentWorkerStore};

    for peer_wins in [false, true] {
        let fixture = Fixture::with_workspace_retry(true).await;
        let h = &fixture.bootstrap.harness;
        let waiting = fixture.bootstrap.admit(None).await;
        fixture.bootstrap.ready().await;

        // Each failed update is the first write in the claim transaction,
        // which is the Sandbox parent fence in this fixture.
        fixture.transient(doc! {"times": 5_i32}.into()).await;
        let now = SystemTime::now();
        let failed = h
            .store
            .claim_agent_work_observed(
                &waiting.id,
                "bootstrap-worker",
                rfc3339_at(now),
                rfc3339_at(now + Duration::from_secs(15)),
            )
            .await
            .expect_err("the parent fence must exhaust its write conflict budget");
        fixture.disable().await;
        assert_eq!(
            failed.detail,
            Some(AgentWorkClaimDetail::WorkspaceWaitParentFenceExhausted {
                revision: waiting.revision,
            })
        );
        assert_eq!(fixture.trace.bodies.load(Ordering::SeqCst), 5);
        assert_eq!(h.stored(&waiting.id).await, waiting);
        let history_before = h.store.agent_log(&waiting.id, 0, 100).await.unwrap();
        let requests_before = h.backend.requests().await.len();
        let attempt = LifecycleAttempt::new(Phase::Execution, Some(&waiting.id))
            .with_workspace_wait_revision(waiting.revision);

        if peer_wins {
            let (peer, _) = fixture.claim(&waiting.id).await;
            assert!(!h
                .worker
                .run_scheduled_observed(&waiting.id, SystemTime::now(), &attempt)
                .await
                .unwrap());
            assert_eq!(h.stored(&waiting.id).await, peer);
            assert_eq!(h.backend.requests().await.len(), requests_before);
            assert_eq!(
                h.store.agent_log(&waiting.id, 0, 100).await.unwrap(),
                history_before
            );
        } else {
            // Run the exact retry without going through the due-page query.
            assert!(h
                .worker
                .run_scheduled_observed(&waiting.id, SystemTime::now(), &attempt)
                .await
                .unwrap());
            let ready = h.stored(&waiting.id).await;
            assert_eq!(ready.status, AgentStatus::Ready);
            assert_eq!(ready.workspace_id, waiting.workspace_id);
            assert_eq!(ready.worktree_id, waiting.worktree_id);
            assert_eq!(ready.work.receipts.len(), 3);
            let log = h.store.agent_log(&waiting.id, 0, 100).await.unwrap();
            assert_eq!(
                log.iter()
                    .filter(|entry| matches!(
                        entry.kind,
                        layer2_core::sandbox::AgentLogKind::StatusChanged {
                            to: AgentStatus::Ready,
                            ..
                        }
                    ))
                    .count(),
                1
            );
            let replay = LifecycleAttempt::new(Phase::Execution, Some(&waiting.id))
                .with_workspace_wait_revision(waiting.revision);
            assert!(!h
                .worker
                .run_scheduled_observed(&waiting.id, SystemTime::now(), &replay)
                .await
                .unwrap());
            assert_eq!(h.store.agent_log(&waiting.id, 0, 100).await.unwrap(), log);
        }

        fixture.cleanup().await;
    }
}
